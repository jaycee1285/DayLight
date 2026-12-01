{
  description = "day-tui — terminal client for the DayLight vault";

  inputs = {
    nixpkgs.url = "github:NixOS/nixpkgs/nixos-unstable";
    # The engine crates live in the DayLight repo. Cargo.toml points at
    # ../DayLight/crates, so the build lays both trees out side by side.
    # Committed files only; `nix flake update daylight` picks up new crate commits.
    daylight = {
      url = "git+file:///home/john/repos/DayLight";
      flake = false;
    };
  };

  outputs = { self, nixpkgs, daylight }:
    let
      systems = [ "x86_64-linux" "aarch64-linux" ];
      forAllSystems = nixpkgs.lib.genAttrs systems;
    in
    {
      packages = forAllSystems (system:
        let
          pkgs = nixpkgs.legacyPackages.${system};
          src = pkgs.runCommand "day-tui-src" { } ''
            mkdir -p $out/DayLight
            cp -r ${self} $out/daylight-tui
            cp -r ${daylight}/crates $out/DayLight/crates
            chmod -R u+w $out
          '';
        in
        rec {
          day-tui = pkgs.rustPlatform.buildRustPackage {
            pname = "day-tui";
            version = "0.1.0";
            inherit src;
            sourceRoot = "day-tui-src/daylight-tui";
            cargoLock.lockFile = ./Cargo.lock;
            meta.mainProgram = "day-tui";
          };
          default = day-tui;
        });

      apps = forAllSystems (system: {
        default = {
          type = "app";
          program = "${self.packages.${system}.day-tui}/bin/day-tui";
        };
      });

      devShells = forAllSystems (system:
        let
          pkgs = nixpkgs.legacyPackages.${system};
        in
        {
          default = pkgs.mkShell {
            packages = with pkgs; [
              cargo
              rustc
              clippy
              rustfmt
              rust-analyzer
              pkg-config
            ];
          };
        });
    };
}
