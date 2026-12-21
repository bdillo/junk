{
  lib,
  stdenvNoCC,
  makeWrapper,
  python3,
  python3Packages,
}:
stdenvNoCC.mkDerivation {
  pname = "extract-article";
  version = "0.1.0";
  src = ./.;
  dontBuild = true;
  nativeBuildInputs = [ makeWrapper ];

  installPhase = ''
    runHook preInstall
    install -Dm755 extract-article "$out/libexec/extract-article/extract-article"
    install -Dm644 trafilatura.cfg "$out/share/extract-article/trafilatura.cfg"
    mkdir -p "$out/bin"
    makeWrapper "${python3}/bin/python3" "$out/bin/extract-article" \
      --add-flags "$out/libexec/extract-article/extract-article" \
      --prefix PATH : "${lib.makeBinPath [ python3Packages.trafilatura ]}" \
      --set-default EXTRACT_ARTICLE_TRAFILATURA_CFG "$out/share/extract-article/trafilatura.cfg"
    runHook postInstall
  '';
}
