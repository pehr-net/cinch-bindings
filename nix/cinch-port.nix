# A Cinch port's library for Nix, from the port's own data: the one function every port's
# flake calls (`cinch-bindings.lib.cinchPort { inherit pkgs; src = ./.; cinch = ...; }`), and
# nothing written per port. It reads package.toml (name, version, licence, `[publish]`) and
# port.json (`exports.module`, the exports module) when the flake is evaluated, builds the
# library from source with the Cinch compiler it is given, and returns:
#
#   library   the install prefix `cinch-project --make-prefix` writes: lib/lib<name>.so.<major>,
#             lib/lib<name>.a, the exports manifest, lib/pkgconfig/<stem>.pc, share/doc/<stem>/;
#             its `pypi` output is the PyPI project `--make-pypi` writes from the same build
#   python    the Python package, built by buildPythonPackage from that project
#   devShell  pkg-config pointed at the library, for a Rust program whose crate turns on the
#             `system` feature (project/rust/build.rs): Nix has no package for a Rust library
#             crate, so a Nix-built Rust program links this library as it links any -sys crate's
#   checks    the Python package imported in a clean environment
#
# `cinch` is the Cinch toolchain's derivation: `bin/cinch-project` and the clang, lld and LLVM it
# drives, with the Stage 3 directory as `cinch.stage` (`${cinch}/lib/cinch/stage3` unless set).
# Packaging that toolchain is the private runner's, and its pin is the caller's flake.lock.
# cinch-bindings' docs/packaging.md says where this fits.
{ pkgs, src, cinch, entry ? null }:
let
  lib = pkgs.lib;
  manifest = builtins.fromTOML (builtins.readFile (src + "/package.toml"));
  port = if builtins.pathExists (src + "/port.json") then builtins.fromJSON (builtins.readFile (src + "/port.json")) else { };
  module = if entry != null then entry else port.exports.module or (throw "cinchPort: name the exports module, in port.json's exports.module or as entry");
  stem = lib.removeSuffix ".cinch" (baseNameOf module);
  name = builtins.replaceStrings [ "-" ] [ "_" ] stem;
  publish = manifest.publish or { };
  stage = cinch.stage or "${cinch}/lib/cinch/stage3";
  python = pkgs.python3;
  # The licence of every library cinch-project links besides the port's own: Cinch's runtime
  # and standard library, Rust's standard library, compiler-rt (project/publish/publish.py).
  bundled = [ "Apache-2.0 WITH LLVM-exception" "Apache-2.0" "MIT" "Unlicense" ];
  meta = {
    description = manifest.description;
    license = map lib.getLicenseFromSpdxId (lib.unique ((lib.splitString " AND " manifest.license) ++ bundled));
    homepage = publish.homepage or publish.repository or null;
    platforms = [ "x86_64-linux" ];
  };

  library = pkgs.stdenv.mkDerivation {
    pname = stem;
    version = manifest.version;
    inherit src meta;
    outputs = [ "out" "pypi" ];
    # What publish.py runs: ld.bfd and llvm-objcopy cut and strip the libraries, patchelf sets
    # the SONAME, setuptools and tomli-w lay out the PyPI project.
    nativeBuildInputs = [
      cinch
      pkgs.binutils-unwrapped
      pkgs.llvm
      pkgs.patchelf
      (python.withPackages (p: [ p.setuptools p.tomli-w ]))
    ];
    # stdenv sets SOURCE_DATE_EPOCH, so file dates in the PyPI project are fixed.
    buildPhase = ''
      runHook preBuild
      export HOME=$TMPDIR CINCH_SHARED_CACHE=$TMPDIR/cinch-cache
      cinch-project --stage ${stage} --root . --out $TMPDIR/build --opt 2 \
        --make-prefix $out --make-pypi $pypi ${module}
      rm -rf $pypi/dist
      runHook postBuild
    '';
    dontInstall = true;
  };

  pythonPackage = python.pkgs.buildPythonPackage {
    pname = stem;
    version = manifest.version;
    pyproject = true;
    src = library.pypi;
    build-system = [ python.pkgs.setuptools ];
    pythonImportsCheck = [ name ];
    inherit meta;
  };
in
{
  inherit library;
  python = pythonPackage;
  devShell = pkgs.mkShell {
    packages = [ pkgs.pkg-config pkgs.cargo pkgs.rustc ];
    PKG_CONFIG_PATH = "${library}/lib/pkgconfig";
  };
  checks.python = pkgs.runCommand "${stem}-python-check" {
    nativeBuildInputs = [ (python.withPackages (_: [ pythonPackage ])) ];
  } ''
    python -I -c 'import ${name}'
    touch $out
  '';
}
