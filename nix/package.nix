{
  lib,
  rustPlatform,
  # flake 的短 commit，进 GET / 的 version 字段，好在 Battlesnake 页面上认出跑的是哪次提交
  rev ? "unknown",
}:

let
  # 版本号只在 Cargo.toml 的 [workspace.package] 里维护一份
  versionLine = builtins.head (
    builtins.filter (
      l: builtins.match "[[:space:]]*version = \"([^\"]+)\"" l != null
    ) (lib.splitString "\n" (builtins.readFile ../Cargo.toml))
  );
  version = builtins.head (
    builtins.match "[[:space:]]*version = \"([^\"]+)\"" versionLine
  );
in

rustPlatform.buildRustPackage {
  pname = "snake-server";
  inherit version;

  # 只把构建需要的文件放进 src：改测试、bench 不触发重编
  src = lib.fileset.toSource {
    root = ../.;
    fileset = lib.fileset.unions [
      ../Cargo.toml
      ../Cargo.lock
      ../crates
    ];
  };

  cargoLock.lockFile = ../Cargo.lock;
  cargoBuildFlags = [
    "-p"
    "snake-server"
  ];
  doCheck = false;

  SNAKE_REV = rev;

  meta = {
    description = "Rust Battlesnake 服务器";
    mainProgram = "snake-server";
    platforms = lib.platforms.linux;
  };
}
