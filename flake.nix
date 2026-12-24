# cinch-bindings for Nix: `lib.cinchPort`, the function a Cinch port's flake calls to build its
# library, Python package and checks from the port's own package.toml and port.json
# (nix/cinch-port.nix). It takes nixpkgs and the Cinch toolchain from the caller, so this flake
# pins nothing itself.
{
  description = "Cinch libraries for Rust and Python: the Nix function a port's flake calls";
  outputs = { self }: {
    lib.cinchPort = import ./nix/cinch-port.nix;
  };
}
