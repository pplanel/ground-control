{
  description = "Ground Control's development environment, and a Matrix homeserver (continuwuity) to try it against";

  inputs = {
    nixpkgs.url = "github:NixOS/nixpkgs/nixpkgs-unstable";
    flake-utils.url = "github:numtide/flake-utils";
    # Only for Zig: the store path the three Macs already have, so a
    # nixpkgs bump doesn't make each of them download Zig and LLVM again.
    nixpkgs-zig.url = "https://api.flakehub.com/f/pinned/NixOS/nixpkgs/0.2605.1016276%2Brev-26f4107e47e3ad0ffd0db220469ba83b6f6d96e8/01a1433c-549b-7ac2-81f6-cad5d560ff29/source.tar.gz";
  };

  outputs = {
    self,
    nixpkgs,
    flake-utils,
    nixpkgs-zig,
  }:
    flake-utils.lib.eachDefaultSystem (system: let
      pkgs = import nixpkgs {inherit system;};
      inherit (pkgs) lib stdenv;

      # nixpkgs' continuwuity links liburing (io_uring) unconditionally, and
      # liburing is Linux-only, so on macOS it doesn't even evaluate. Its
      # RocksDB doesn't need it; dropping it there is enough. Hydra never
      # builds it for Darwin, so the first build here is from source.
      continuwuity = pkgs.matrix-continuwuity.overrideAttrs (old:
        lib.optionalAttrs stdenv.hostPlatform.isDarwin {
          buildInputs = lib.filter (p: (p.pname or "") != "liburing") old.buildInputs;
          doCheck = false;
        });
    in {
      packages.continuwuity = continuwuity;

      # Kept out of the dev shell: entering it shouldn't build a homeserver.
      apps.continuwuity = {
        type = "app";
        program = lib.getExe continuwuity;
      };

      devShells.default = pkgs.mkShell {
        packages = [
          nixpkgs-zig.legacyPackages.${system}.zig
        ];
      };
    });
}
