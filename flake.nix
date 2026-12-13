{
  description = "Wayland-Ready Tasks + Calendar + Manual Time Logging App — migrated";

  # To activate:
  #   cp flake.nix flake.nix.bak && cp flake.nix.proposed flake.nix
  #   nix flake update config
  # To revert:
  #   cp flake.nix.bak flake.nix && rm flake.nix.bak

  inputs = {
    config.url = "github:jaycee1285/config";
    nixpkgs.follows = "config/nixpkgs";
    flake-utils.url = "github:numtide/flake-utils";
    rust-overlay = {
      url = "github:oxalica/rust-overlay";
      inputs.nixpkgs.follows = "nixpkgs";
    };
  };

  outputs = { self, nixpkgs, config, flake-utils, rust-overlay }:
    flake-utils.lib.eachDefaultSystem (system:
      let
        overlays = [ (import rust-overlay) ];
        pkgs = import nixpkgs { inherit system overlays; };
        libs = config.lib.runtimeLibs pkgs;

        ndkVersion = "27.2.12479018";

        rustToolchain = pkgs.rust-bin.stable.latest.default.override {
          extensions = [ "rust-src" "rust-analyzer" ];
          targets = [
            "x86_64-unknown-linux-gnu"
            "aarch64-linux-android"
            "armv7-linux-androideabi"
            "i686-linux-android"
            "x86_64-linux-android"
          ];
        };

        # DayLight = Tauri WebKit + eframe overlays; shared module covers both.
        runtimeLibs = libs.tauri ++ libs.egui;

        buildInputs = runtimeLibs ++ (with pkgs; [
          librsvg atk harfbuzz wayland-protocols
        ]);

        nativeBuildInputs = with pkgs; [
          pkg-config gobject-introspection wrapGAppsHook3
        ];

        bunDeps = pkgs.stdenvNoCC.mkDerivation {
          pname = "daylight-bun-deps";
          version = "0.2.0";
          src = ./.;
          nativeBuildInputs = [ pkgs.bun pkgs.cacert ];
          buildPhase = ''
            export HOME=$(mktemp -d)
            bun install --frozen-lockfile --linker hoisted
          '';
          installPhase = ''
            mkdir -p $out
            cp -r node_modules $out/
          '';
          outputHashAlgo = "sha256";
          outputHashMode = "recursive";
          outputHash = "sha256-a/2dee6cqIW8DkAWuL4SN097oAo3aiG4MTMGGG3QmBw=";
        };
      in
      {
        libs.declared = {
          categories = [ "tauri" "egui" ];
          local = [ "librsvg" "atk" "harfbuzz" ];
        };

        packages.default = pkgs.rustPlatform.buildRustPackage {
          pname = "daylight";
          version = "0.2.0";
          src = ./.;
          cargoHash = "sha256-gQiQHBA5rSJdA9qH9YQOHv6eoa2Hl4VeRYUpy4zmlMs=";

          cargoRoot = "src-tauri";
          buildAndTestSubdir = "src-tauri";

          nativeBuildInputs = with pkgs; [
            pkg-config gobject-introspection wrapGAppsHook3 bun nodejs_22
          ];

          inherit buildInputs;

          doCheck = false;
          CARGO_BUILD_TARGET = "";
          OPENSSL_DIR = "${pkgs.openssl.dev}";
          OPENSSL_LIB_DIR = "${pkgs.openssl.out}/lib";
          OPENSSL_INCLUDE_DIR = "${pkgs.openssl.dev}/include";

          preBuild = ''
            cp -r ${bunDeps}/node_modules .
            chmod -R u+w node_modules
            patchShebangs node_modules
            export HOME=$(mktemp -d)
            ./node_modules/.bin/svelte-kit sync
            ./node_modules/.bin/vite build
          '';

          postFixup = ''
            wrapProgram $out/bin/daylight \
              --prefix LD_LIBRARY_PATH : "${pkgs.lib.makeLibraryPath runtimeLibs}" \
              --set GIO_MODULE_DIR "${pkgs.glib-networking}/lib/gio/modules" \
              --set WEBKIT_DISABLE_COMPOSITING_MODE "1" \
              --set __EGL_VENDOR_LIBRARY_FILENAMES "${pkgs.mesa}/share/glvnd/egl_vendor.d/50_mesa.json" \
              --set LIBGL_DRIVERS_PATH "${pkgs.mesa}/lib/dri" \
              --set GBM_BACKENDS_PATH "${pkgs.mesa}/lib/gbm" \
              --prefix XDG_DATA_DIRS : "${pkgs.gtk3}/share/gsettings-schemas/${pkgs.gtk3.name}:${pkgs.gsettings-desktop-schemas}/share/gsettings-schemas/${pkgs.gsettings-desktop-schemas.name}"
          '';
        };

        # Terminal client. Only crates/ goes into the build, so app/UI edits
        # don't rebuild it. `nix build .#day-tui`, `nix run .#day-tui`.
        packages.day-tui = pkgs.rustPlatform.buildRustPackage {
          pname = "day-tui";
          version = "0.1.0";
          src = pkgs.lib.fileset.toSource {
            root = ./.;
            # Keep local path builds source-only, just like clean Git inputs.
            fileset = with pkgs.lib.fileset; difference
              (unions [
                ./crates/daylight-core
                ./crates/daylight-protocol
                ./crates/day-tui
              ])
              (unions [
                (maybeMissing ./crates/daylight-core/target)
                (maybeMissing ./crates/daylight-protocol/target)
                (maybeMissing ./crates/day-tui/target)
              ]);
          };
          cargoRoot = "crates/day-tui";
          buildAndTestSubdir = "crates/day-tui";
          cargoLock.lockFile = ./crates/day-tui/Cargo.lock;
          meta.mainProgram = "day-tui";
        };

        devShells.default = pkgs.mkShell {
          inherit buildInputs nativeBuildInputs;

          packages = with pkgs; [
            nodejs_22 bun rustToolchain cargo-watch cargo-tauri jdk17 just patchelf
          ];

          OPENSSL_DIR = "${pkgs.openssl.dev}";
          OPENSSL_LIB_DIR = "${pkgs.openssl.out}/lib";
          OPENSSL_INCLUDE_DIR = "${pkgs.openssl.dev}/include";

          PKG_CONFIG_PATH = pkgs.lib.makeSearchPath "lib/pkgconfig" [
            pkgs.glib.dev pkgs.gtk3.dev pkgs.webkitgtk_4_1.dev
            pkgs.libsoup_3.dev pkgs.cairo.dev pkgs.pango.dev
            pkgs.gdk-pixbuf.dev pkgs.atk.dev pkgs.harfbuzz.dev
            pkgs.openssl.dev pkgs.dbus.dev pkgs.wayland.dev
            pkgs.libxkbcommon.dev
          ];

          shellHook = ''
            export LD_LIBRARY_PATH="${pkgs.lib.makeLibraryPath runtimeLibs}:$LD_LIBRARY_PATH"
            export GIO_MODULE_DIR="${pkgs.glib-networking}/lib/gio/modules"
            export WEBKIT_DISABLE_COMPOSITING_MODE=1
            # Use the flake's Mesa for EGL/GBM, not /run/opengl-driver: a system Mesa that
            # differs from the locked nixpkgs aborts WebKit with EGL_BAD_PARAMETER.
            export __EGL_VENDOR_LIBRARY_FILENAMES="${pkgs.mesa}/share/glvnd/egl_vendor.d/50_mesa.json"
            export LIBGL_DRIVERS_PATH="${pkgs.mesa}/lib/dri"
            export GBM_BACKENDS_PATH="${pkgs.mesa}/lib/gbm"
            export XDG_DATA_DIRS="${pkgs.gtk3}/share/gsettings-schemas/${pkgs.gtk3.name}:${pkgs.gsettings-desktop-schemas}/share/gsettings-schemas/${pkgs.gsettings-desktop-schemas.name}:$XDG_DATA_DIRS"
            export PATH="$HOME/.cargo/bin:$PATH"
            export JAVA_HOME="${pkgs.jdk17}"

            ANDROID_SDK_OUTPUT="$(nix build --no-link --print-out-paths "$HOME/repos/config#android-sdk")"
            export ANDROID_HOME="$ANDROID_SDK_OUTPUT/libexec/android-sdk"
            export ANDROID_SDK_ROOT="$ANDROID_HOME"
            export NDK_HOME="$ANDROID_HOME/ndk/${ndkVersion}"
            export PATH="$ANDROID_HOME/platform-tools:$ANDROID_HOME/cmdline-tools/latest/bin:$PATH"
            export LD_LIBRARY_PATH="$NDK_HOME/toolchains/llvm/prebuilt/linux-x86_64/lib64:$LD_LIBRARY_PATH"
            ANDROID_STATUS="shared Nix SDK at $ANDROID_HOME"

            echo "══════════════════════════════════════════════"
            echo "  DayLight dev environment (migrated to config-canary shared libs)"
            echo "══════════════════════════════════════════════"
            echo "  Rust:  $(rustc --version)"
            echo "  Bun:   $(bun --version)"
            echo "  Android SDK: $ANDROID_STATUS"
          '';
        };
      });
}
