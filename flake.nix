{
  description = "Standout development and release tools";

  inputs = {
    nixpkgs.url = "git+https://github.com/NixOS/nixpkgs?ref=nixpkgs-unstable&rev=478c8314389ef60a6286b825d8ab363ab62f73bd&shallow=1";
    rust-overlay = {
      url = "git+https://github.com/oxalica/rust-overlay?ref=master&rev=1928353e39033deab9c4e158c48ece41258878ce&shallow=1";
      inputs.nixpkgs.follows = "nixpkgs";
    };
  };

  outputs =
    {
      nixpkgs,
      rust-overlay,
      ...
    }:
    let
      systems = [
        "aarch64-darwin"
        "aarch64-linux"
        "x86_64-linux"
      ];
    in
    {
      devShells = nixpkgs.lib.genAttrs systems (
        system:
        let
          pkgs = import nixpkgs {
            inherit system;
            overlays = [ rust-overlay.overlays.default ];
          };
          # macOS uses Xcode's compiler and SDK when Cargo links binaries.
          rust = (pkgs.rust-bin.fromRustupToolchainFile ./rust-toolchain.toml).overrideAttrs (
            pkgs.lib.optionalAttrs pkgs.stdenv.hostPlatform.isDarwin {
              propagatedBuildInputs = [ ];
              depsHostHostPropagated = [ ];
              depsTargetTargetPropagated = [ ];
            }
          );
          mkShell = if pkgs.stdenv.hostPlatform.isDarwin then pkgs.mkShellNoCC else pkgs.mkShell;
          # The publisher was tested with this cargo-release and the toolchain
          # in rust-toolchain.toml; nixpkgs ships a later major version.
          cargo-release = pkgs.cargo-release.overrideAttrs (
            finalAttrs: _: {
              version = "0.25.22";
              src = pkgs.fetchFromGitHub {
                owner = "crate-ci";
                repo = "cargo-release";
                tag = "v${finalAttrs.version}";
                hash = "sha256-NFI7UIHbo1xcH+pXim3ar8hvkn2EdIFpI2rpsivhVHg=";
              };
              cargoHash = "sha256-RJfg11FyecDKFIsXx5c3R/qC5c81N3WYjd2pU4sw/ng=";
              doCheck = false;
            }
          );
          # scripts/nix-shell.sh computes the same hash to tell whether it
          # already runs inside this checkout's current shell.
          shellId = builtins.hashString "sha256" (
            builtins.readFile ./flake.nix
            + builtins.readFile ./flake.lock
            + builtins.readFile ./rust-toolchain.toml
            + builtins.readFile ./scripts/cache-env.sh
          );
          tools = with pkgs; [
            rust
            sccache
            doppler
            git
            jq
            lefthook
            markdownlint-cli
            prettier
            python3
            shellcheck
          ];
          # NAME is empty for the default shell; scripts/nix-shell.sh expects
          # STANDOUT_NIX_SHELL to be NAME-shellId otherwise.
          shellHook = name: ''
            export STANDOUT_NIX_SHELL=${pkgs.lib.optionalString (name != "") "${name}-"}${shellId}
            source ${./scripts/cache-env.sh} || exit 1
            ${pkgs.lib.optionalString pkgs.stdenv.hostPlatform.isDarwin "unset MACOSX_DEPLOYMENT_TARGET"}
          '';
        in
        {
          default = mkShell {
            packages = tools;
            shellHook = shellHook "";
          };
          # cargo-release builds from source (no binary cache has it), so only
          # the publisher's shell carries it.
          release = mkShell {
            packages = tools ++ [ cargo-release ];
            shellHook = shellHook "release";
          };
        }
      );
    };
}
