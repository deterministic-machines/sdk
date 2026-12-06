{
  description = "dvm.run's SDKs";

  inputs = {
    nixpkgs.url = "github:NixOS/nixpkgs/nixos-unstable";
    flake-utils.url = "github:numtide/flake-utils";
  };

  outputs =
    { nixpkgs, flake-utils, ... }:
    flake-utils.lib.eachDefaultSystem (
      system:
      let
        pkgs = import nixpkgs { inherit system; };
        # A static program the platform mounts in each sandbox, at /.dvm.
        guestProgram =
          name:
          pkgs.pkgsStatic.rustPlatform.buildRustPackage {
            pname = name;
            version = (pkgs.lib.importTOML ./rust/${name}/Cargo.toml).package.version;
            src = pkgs.lib.fileset.toSource {
              root = ./rust;
              fileset = pkgs.lib.fileset.unions [
                ./rust/Cargo.toml
                ./rust/Cargo.lock
                ./rust/desktop-input
                ./rust/dvm-api
                ./rust/dvm-run
                ./rust/sandbox-server
              ];
            };
            cargoLock.lockFile = ./rust/Cargo.lock;
            cargoBuildFlags = [ "--package" name ];
            preBuild = "unset NIX_CFLAGS_LINK";
            doCheck = false;
            meta.platforms = [ "x86_64-linux" ];
          };
        sandboxServer = guestProgram "sandbox-server";
      in
      {
        packages = pkgs.lib.optionalAttrs (system == "x86_64-linux") {
          sandbox-server = sandboxServer;
          desktop-input = guestProgram "desktop-input";
          default = sandboxServer;
        };
        devShells.default = pkgs.mkShell {
          packages = [
            # The Python SDK's tests, and its build for PyPI.
            (pkgs.python3.withPackages (packages: [
              packages.httpx
              packages.pytest
              packages.build
            ]))
            pkgs.uv
            # The JS SDK's tests run its TypeScript as it is, and its build.
            pkgs.nodejs_24
            # The Rust SDK's.
            pkgs.cargo
            pkgs.rustc
            pkgs.clippy
            pkgs.rustfmt
            # desktop-input's tests give their input to a real display.
            pkgs.xvfb
          ];
        };
      }
    );
}
