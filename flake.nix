{
  description = "Ground Control's development environment, and a Matrix homeserver (continuwuity) to try it against";

  inputs = {
    nixpkgs.url = "github:NixOS/nixpkgs/nixpkgs-unstable";
    flake-utils.url = "github:numtide/flake-utils";
  };

  outputs = {
    self,
    nixpkgs,
    flake-utils,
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
          pkgs.zig
        ];
      };
    });
}
