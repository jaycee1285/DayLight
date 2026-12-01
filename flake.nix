{
  description = "day-tui — terminal client for the DayLight vault";

  inputs = {
    nixpkgs.url = "github:NixOS/nixpkgs/nixos-unstable";
  };

  # No packages.default yet: the path dependencies on ../DayLight/crates are outside
  # this flake's source tree, so buildRustPackage cannot see them. Run through the
  # devShell (`nix develop -c cargo run --release`) until the crates are vendored.
  outputs = { self, nixpkgs }:
    let
      systems = [ "x86_64-linux" "aarch64-linux" ];
      forAllSystems = nixpkgs.lib.genAttrs systems;
    in
    {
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
