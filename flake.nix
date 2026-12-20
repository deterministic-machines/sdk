{
  description = "dvm.run's SDKs";

  inputs = {
    nixpkgs.url = "github:NixOS/nixpkgs/nixos-unstable";
    rust-overlay.url = "github:oxalica/rust-overlay/8afee9fa8caa877a4feb65adc33e8d72f3747dc9";
    rust-overlay.inputs.nixpkgs.follows = "nixpkgs";
    flake-utils.url = "github:numtide/flake-utils";
  };

  outputs =
    {
      nixpkgs,
      flake-utils,
      rust-overlay,
      ...
    }:
    flake-utils.lib.eachDefaultSystem (
      system:
      let
        pkgs = import nixpkgs {
          inherit system;
          overlays = [ (import rust-overlay) ];
        };
        rust = pkgs.rust-bin.stable."1.99.0".minimal.override {
          extensions = [
            "clippy"
            "rustfmt"
          ];
          targets = [ "wasm32-unknown-unknown" ];
        };
        rustSource = pkgs.lib.fileset.toSource {
          root = ./rust;
          fileset = pkgs.lib.fileset.unions [
            ./rust/Cargo.toml
            ./rust/Cargo.lock
            ./rust/bindings
            ./rust/desktop-input
            ./rust/dvm-api
            ./rust/dvm-run
            ./rust/sandbox-server
          ];
        };
        rustPlatform = pkgs.makeRustPlatform {
          cargo = rust;
          rustc = rust;
        };
        binding =
          language: buildPhase: installPhase:
          rustPlatform.buildRustPackage {
            pname = "dvm-run-${language}";
            version = (pkgs.lib.importTOML ./rust/bindings/Cargo.toml).package.version;
            src = rustSource;
            cargoLock.lockFile = ./rust/Cargo.lock;
            nativeBuildInputs = [
              pkgs.python3
              pkgs.wasm-bindgen-cli
              pkgs.pkg-config
            ];
            buildInputs = pkgs.lib.optional (language == "python") pkgs.aws-lc;
            inherit buildPhase installPhase;
            doCheck = false;
          };
        pythonSdk =
          binding "python"
            ''
              cargo build --release --offline --locked -p dvm-bindings
            ''
            ''
              cp -r ${./python} $out
              chmod -R u+w $out
              install -m444 dvm-run/tests/fixtures/desktop.film $out/tests/desktop.film
              cp target/release/lib_dvm.so $out/src/dvm/_dvm.so
            '';
        jsSdk =
          binding "js"
            ''
              cargo build --release --offline --locked -p dvm-bindings --target wasm32-unknown-unknown
            ''
            ''
              cp -r ${./js} $out
              chmod -R u+w $out
              install -m444 dvm-run/tests/fixtures/desktop.film $out/test/desktop.film
              wasm-bindgen --target web --out-dir $out/src/wasm --out-name core target/wasm32-unknown-unknown/release/_dvm.wasm
            '';
        # A static program the platform mounts in each sandbox, at /.dvm.
        guestProgram =
          name:
          pkgs.pkgsStatic.rustPlatform.buildRustPackage {
            pname = name;
            version = (pkgs.lib.importTOML ./rust/${name}/Cargo.toml).package.version;
            src = rustSource;
            cargoLock.lockFile = ./rust/Cargo.lock;
            cargoBuildFlags = [
              "--package"
              name
            ];
            preBuild = "unset NIX_CFLAGS_LINK";
            doCheck = false;
            meta.platforms = [ "x86_64-linux" ];
          };
        sandboxServer = guestProgram "sandbox-server";
        cli = pkgs.pkgsStatic.rustPlatform.buildRustPackage {
          pname = "dvm";
          version = (pkgs.lib.importTOML ./rust/dvm-run/Cargo.toml).package.version;
          src = rustSource;
          cargoLock.lockFile = ./rust/Cargo.lock;
          cargoBuildFlags = [ "--package" "dvm-run" "--bin" "dvm" ];
          nativeBuildInputs = [ pkgs.binutils ];
          dontCargoUseSystemLibs = true;
          preBuild = "unset NIX_CFLAGS_LINK";
          doCheck = false;
          postInstall = ''
            if readelf -l -d "$out/bin/dvm" | grep -E 'INTERP|NEEDED'; then
              echo "dvm must be statically linked" >&2
              exit 1
            fi
            "$out/bin/dvm" --version
          '';
        };
      in
      {
        packages = pkgs.lib.optionalAttrs (system == "x86_64-linux") {
          dvm = cli;
          js-sdk = jsSdk;
          python-sdk = pythonSdk;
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
            rust
            pkgs.wasm-bindgen-cli
            pkgs.maturin
            # desktop-input's tests give their input to a real display.
            pkgs.xvfb
          ];
        };
      }
    );
}
