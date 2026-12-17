{
  lib,
  stdenv,
  rustPlatform,
  pkg-config,
  wayland,
  libxkbcommon,
  fontconfig,
  freetype,
  expat,
  vulkan-loader,
  libpulseaudio,
  pipewire,
  pam,
  dbus,
}:

rustPlatform.buildRustPackage {
  pname = "kanade";
  version = "0.1.12";

  src = ../..;

  cargoLock.lockFile = ../../Cargo.lock;

  # bindgen, which the PipeWire bindings build with, needs clang and libclang
  nativeBuildInputs = [
    pkg-config
    rustPlatform.bindgenHook
  ];

  buildInputs = [
    wayland
    libxkbcommon
    fontconfig
    freetype
    expat
    vulkan-loader
    libpulseaudio
    pipewire
    pam
    dbus
  ];

  # the shell and the installer TUI are separate binaries built from one tree
  cargoBuildFlags = [
    "--workspace"
    "--bins"
  ];

  # E2E, the session checks and the baselines are manual; the project's CI runs the tests
  doCheck = false;

  installPhase = ''
    runHook preInstall

    releaseDir="target/${stdenv.hostPlatform.rust.rustcTargetSpec}/release"
    if [ ! -x "$releaseDir/kanade" ]; then
      releaseDir="target/release"
    fi

    install -Dm755 "$releaseDir/kanade" $out/bin/kanade
    install -Dm755 "$releaseDir/kanade-install" $out/bin/kanade-install

    install -Dm644 dist/kanade.service $out/lib/systemd/user/kanade.service
    substituteInPlace $out/lib/systemd/user/kanade.service \
      --replace-fail 'ExecStart=%h/.cargo/bin/kanade' "ExecStart=$out/bin/kanade"
    install -Dm644 dist/kanade.png $out/share/icons/hicolor/256x256/apps/kanade.png
    # the installer TUI finds this from $out/bin at ../share/kanade/install.sh
    install -Dm644 scripts/install $out/share/kanade/install.sh

    install -Dm644 LICENSE $out/share/licenses/kanade/LICENSE
    install -Dm644 NOTICE $out/share/licenses/kanade/NOTICE
    install -Dm644 THIRD_PARTY_NOTICES.md $out/share/licenses/kanade/THIRD_PARTY_NOTICES.md
  '' + lib.optionalString (stdenv.buildPlatform.canExecute stdenv.hostPlatform) ''
    mkdir -p \
      $out/share/bash-completion/completions \
      $out/share/fish/vendor_completions.d \
      $out/share/zsh/site-functions
    $out/bin/kanade completions bash > $out/share/bash-completion/completions/kanade
    $out/bin/kanade completions fish > $out/share/fish/vendor_completions.d/kanade.fish
    $out/bin/kanade completions zsh > $out/share/zsh/site-functions/_kanade
  '' + ''
    runHook postInstall
  '';

  meta = {
    description = "An Island-first desktop shell for niri and Umbriel";
    homepage = "https://github.com/LazyGreed/kanade";
    license = lib.licenses.asl20;
    mainProgram = "kanade";
    platforms = lib.platforms.linux;
  };
}
