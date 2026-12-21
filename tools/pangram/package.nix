{
  lib,
  stdenvNoCC,
  uv,
  python3,
}:
stdenvNoCC.mkDerivation {
  pname = "pangram";
  version = "0.1.0";
  src = ./.;
  dontBuild = true;

  installPhase = ''
    runHook preInstall
    install -Dm755 pangram "$out/libexec/pangram/pangram"
    mkdir -p "$out/bin"
    cat > "$out/bin/pangram" <<EOF
    #!/bin/sh
    export PATH="\$PATH:${lib.makeBinPath [ python3 ]}"
    exec "${uv}/bin/uv" run --script "$out/libexec/pangram/pangram" "\$@"
    EOF
    chmod 755 "$out/bin/pangram"
    runHook postInstall
  '';
}
