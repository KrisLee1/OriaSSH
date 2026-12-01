# 构建与发布

从仓库根目录操作。应用版本当前由 `package.json`、`src-tauri/Cargo.toml`、`src-tauri/Cargo.lock` 和 `src-tauri/tauri.conf.json` 共同确定；发布标签必须为对应的 `vX.Y.Z` 正式版本。CI 使用 Node 24.19.0、pnpm 11.24.0、Rust 1.98.0，依赖按锁文件安装，Actions 固定到提交 SHA。

## GitHub 仓库更名

1. 选择没有发布或打标签任务运行的时段。用管理员账号进入原仓库 **Settings → General → Repository name**，将 `OriaTunnel` 改成 `OriaSSH` 并点击 **Rename**。在原仓库内改名会保留提交、Issues、PR 和 Releases。保留旧名空闲，GitHub 才能持续转发旧地址。[GitHub 仓库更名说明](https://docs.github.com/en/repositories/creating-and-managing-repositories/renaming-a-repository)
2. 改名后在各本地克隆中执行下面的命令。第一条只更新该克隆的远程地址。第二条读取远端 `master` 的提交编号，可与改名前的编号比对。

   ```sh
   git remote set-url origin git@github.com:KrisLee1/OriaSSH.git
   git ls-remote --exit-code origin refs/heads/master
   ```

3. 用下面的命令验证新旧地址都能取到同一份更新清单。已安装的 v0.5.0 使用旧地址。检查清单内四个平台的下载链接仍可打开，保留已发布安装包的原文件名、签名和标签。

   ```sh
   (
     set -eu
     check_dir=$(mktemp -d)
     trap 'rm -rf "$check_dir"' EXIT
     for repo in OriaTunnel OriaSSH; do
       curl -fsSL "https://github.com/KrisLee1/$repo/releases/latest/download/latest.json" -o "$check_dir/$repo.json"
     done
     cmp "$check_dir/OriaTunnel.json" "$check_dir/OriaSSH.json"
   )
   ```

4. 更名已合入 `master`，发布工作流使用 `KrisLee1/OriaSSH`。发布 v1.0.0 前，须在隔离的 macOS 和 Windows 安装中从 v0.5.0 更新，检查重启、工作区、登录启动及 VNC 关联。Windows 同时核对已有安装目录、卸载条目和快捷方式。被动更新沿用已保存的安装语言，缺少此偏好时使用系统语言。

macOS 应用内更新替换现有的应用包。原来装在 `/Applications/OriaTunnel.app` 的副本可继续使用该路径，应用内显示 OriaSSH。新的安装映像提供 `OriaSSH.app`。

其他仓库若通过 `uses:` 引用由本仓库提供的 GitHub Action，需更新引用。项目级 GitHub Pages 站点也需单独检查访问地址。README 的官网演示入口使用 `/oria-ssh#workspace`。部署新版官网时应同时启用旧产品路径到新路径的跳转。[GitHub 仓库更名说明](https://docs.github.com/en/repositories/creating-and-managing-repositories/renaming-a-repository)

v1.0.0 的四个平台在 GitHub 托管运行器中安装经过 SHA-256 核对的 v0.5.0，再用本次签名产物覆盖升级。Windows 检查安装目录、卸载条目、快捷方式、登录启动项和 VNC 注册；macOS 在旧应用路径启动新版并检查签名、可执行文件和 VNC 声明。两个系统都使用隔离工作区检查重启后的配置。

## 版本准备与本地预检

2.0.0 的更新正文位于 [v2.0.0.md](releases/v2.0.0.md)。先同步四个应用版本文件，再运行下面的本地检查；`tools/update-verifier` 是独立验证工具，不随应用升版。签名测试中的历史版本与公开签名夹具保持绑定，不应批量替换为当前版本。

```sh
pnpm test
pnpm build
node --test scripts/check-update-secrets.node-test.mjs scripts/release/release.node-test.mjs
node scripts/release/config.mjs
cargo test --locked --manifest-path tools/update-verifier/Cargo.toml
cargo test --locked --manifest-path src-tauri/Cargo.toml --lib -- --skip credentials::tests::
cargo test --locked --manifest-path src-tauri/Cargo.toml --bin oriassh --test cli_help --test local_forward --test commands_exec --test terminal_pty --test supervision --test service_controller
cargo fmt --manifest-path src-tauri/Cargo.toml --all --check
cargo clippy --locked --manifest-path src-tauri/Cargo.toml --all-targets -- -D warnings
```

本地 Mac 检查只能证明对应本机范围，四个发布目标仍须通过工作流。实际打标签和构建草稿前，核对工作区已按授权提交、源码版本与标签一致，并将该源提交用于全部产物；未提交改动不能归属于已有 HEAD 的发布收据。仅更新版本号和文档不会触发发布。发布候选的 README 可提前同步新版本下载入口；在对应版本公开前，新入口暂不可用。

2.0.0 的升级验收从已发布的 v1.0.0 开始。在隔离安装中保留已有工作区和设置，使用候选包升级并重启，核对主机、服务与转发可见。打开新终端执行 `oriassh --version`（预期 `oriassh 2.0.0`）及 `oriassh help`，用回环 SSH 主机验证首次授权、终端接管和文件传输。Windows 同时检查 CLI 的 PATH；macOS 按 DMG 或 PKG 的实际安装方式检查命令入口。[安装说明](USAGE.md#使用本机-agent-cli)

## 工作流

| 工作流 | 入口 | 结果 |
| --- | --- | --- |
| `Quality gates` | master 更新、PR、手动 | 前端全量测试/构建、发布脚本测试；四个平台的 Rust 格式、Clippy、库测试及隔离回环集成测试 |
| `Check updater signing secrets` | 预检脚本更新、手动 | 对公开随机探针签名，再用应用内公钥验签和检查版本绑定；不创建 Release |
| `Build release draft` | `v*` 标签、手动 | `validate` 仅生成 Actions 产物；`draft` 或版本标签汇总完整 Release 草稿；不自动公开 |
| `Publish verified release` | 在 master 手动输入已有草稿标签 | 重新下载草稿全部资产，核对哈希、目标、源提交、版本与签名，再发布并设为 Latest |

普通 master 更新不会发布版本。发布构建不接收其他分支的手动执行；外部 PR 的质量检查不读取发布密钥。构建任务只有 `contents: read`，创建草稿和正式发布任务单独使用 `contents: write`。

## 配置 GitHub Secrets

在仓库 Settings → Secrets and variables → Actions 添加以下仓库 Secrets。密钥和口令不要写进源码、命令参数、工作流文本或聊天；此表只列名称与用途。

| Secret | 内容 |
| --- | --- |
| `TAURI_SIGNING_PRIVATE_KEY` | 更新私钥 `.key` 文件的完整内容；不是文件路径，也不是 `.pub` 文件 |
| `TAURI_SIGNING_PRIVATE_KEY_PASSWORD` | 创建这把更新私钥时的原口令；只有确定创建时为空才可留空 |
| `APPLE_CERTIFICATE` | Developer ID Application 证书及私钥导出的 `.p12` 文件的 Base64 内容 |
| `APPLE_CERTIFICATE_PASSWORD` | 导出该 `.p12` 文件时设置的密码 |
| `APPLE_SIGNING_IDENTITY` | 对应的完整 Developer ID Application 签名身份名称 |
| `APPLE_ID` | 该 Apple Developer 账号的登录邮箱 |
| `APPLE_PASSWORD` | Apple 账户生成的应用专用密码，用于提交公证 |
| `APPLE_TEAM_ID` | 证书所属的 10 位 Apple Team ID |

`APPLE_PASSWORD` 与 `.p12` 密码、更新私钥口令各不相同。忘记 Apple 应用专用密码时，可在 [Apple 账户](https://account.apple.com/) 的「登录和安全 → 应用专用密码」生成新的密码；更新 GitHub Secret 即可。`.p12` 密码可通过重新导出证书重新设置。更新私钥的原口令无法据公钥恢复；更换更新密钥必须同步应用公钥，并考虑旧客户端的手动安装路径。

macOS 工作流创建临时钥匙串和 notarytool 配置，结束后删除证书临时文件及钥匙串并恢复原搜索列表。无需配置额外的钥匙串密码 Secret。仅更新产物签名步骤得到 Tauri 更新私钥；Cargo、图标脚本和平台构建不接收该私钥。

## 构建及检查

1. 先运行 `Check updater signing secrets`。成功结果必须包含版本绑定签名已通过应用公钥验证；Secret 名称存在不代表密钥可用。
2. 在 master 运行 `Build release draft`，首次选 `validate`。可留空 `tag` 以使用源码版本，或输入一致的 `vX.Y.Z`。
3. 等待 Windows x64/ARM64、macOS Apple Silicon/Intel 四个平台全部通过。任一目标缺失或检查失败，不生成可发布草稿。
4. 检查 `release-*` Actions 产物与各平台安装包；产物保存 7 天。完成首次欢迎设置和应用图标验收，并记录实际平台及设备范围。
5. 再运行 `Build release draft` 的 `draft` 模式，或推送一致版本标签以自动创建草稿。

```sh
# 先完成各版本文件更新并提交；示例标签须替换为实际源码版本。
git tag v2.0.0
git push origin v2.0.0
```

不要移动已有正式版本标签，也不要覆盖已公开的同版本资产。失败的同源提交草稿允许重新构建并替换资产。修复代码后重建尚未公开的草稿时，在手动 `draft` 模式填写 `replaceDraftCommit` 为草稿原来的完整 40 位 SHA；元数据必须匹配，且新提交须为原提交的后继。已有版本标签仍须指向当前源码，不移动标签。四平台新产物全部通过验证后才替换草稿资产；已公开版本只能通过更高版本修复。构建与正式发布共用并发锁，避免汇总时发布不完整草稿。

## 更新日志

有人工编写的更新日志时，保存为 `docs/releases/vX.Y.Z.md`；构建草稿将同一正文写入 GitHub Release 和 `latest.json` 的 `notes`，供应用内更新展示。缺少该文件时沿用 GitHub 自动生成的日志；空文件会阻止生成草稿。发布前核对日志与最终版本一致。

## 产物与更新清单

| 目标 | 安装包 | 更新包 | latest.json 平台键 |
| --- | --- | --- | --- |
| Windows x64 | `OriaSSH_X.Y.Z_x64-setup.exe` | 同一 NSIS 安装器及 `.sig` | `windows-x86_64-nsis` |
| Windows ARM64 | `OriaSSH_X.Y.Z_arm64-setup.exe` | 同一 NSIS 安装器及 `.sig` | `windows-aarch64-nsis` |
| macOS Apple Silicon | `OriaSSH_X.Y.Z_aarch64.dmg` 及同名 DMG ZIP | `OriaSSH_X.Y.Z_aarch64.app.tar.gz` 及 `.sig` | `darwin-aarch64` |
| macOS Intel | `OriaSSH_X.Y.Z_x64.dmg` 及同名 DMG ZIP | `OriaSSH_X.Y.Z_x86_64.app.tar.gz` 及 `.sig` | `darwin-x86_64` |

配置仓库变量 `ORIASSH_INSTALLER_IDENTITY` 并在签名钥匙串中安装匹配的 Developer ID Installer 身份后，macOS 签名任务还会生成同架构的 PKG，同时安装桌面应用和 CLI。收集产物时会核对 PKG 的签名评估和公证票据。

macOS 沿用 `scripts/package-mac.sh --signed --target ...`：App 签名、公证及装订后放进 DMG；保留卷/Finder 文件图标后，对最终 DMG 签名、公证、装订并生成 DMG ZIP。Apple 票据服务网络错误（stapler 退出码 68）最多重试三次，其他失败立即停止，最终仍须装订及验证成功。更新 TAR 从最终带票据的 App 生成，禁用 AppleDouble 旁车文件，并重新解包核对单一 App 根目录、签名和装订票据；架构名称在签名前确定；DMG ZIP 不是应用内更新包。

Windows 检查应用二进制的 PE 架构和 GUI 子系统；NSIS 自身的引导程序架构不能用来判断包内应用架构。当前流水线提供 Tauri 更新签名，未接入 Windows Authenticode 证书。

许可证按仓库根目录 `LICENSE` 打包到应用的 `licenses/OriaSSH_GPL-3.0.txt`。macOS 对最终 App 及更新 TAR 解包内容逐字节核对；Windows 核对 NSIS 的许可证页面输入和将原文安装到应用目录的资源指令，缺失或不一致即失败。

每个平台生成包含版本、目标、提交、许可证 SHA-256 及所有资产 SHA-256 的 receipt。汇总任务逐一验证四套 receipt、文件、哈希及 Minisign 版本/文件名绑定，然后生成唯一 `latest.json`。清单下载 URL 固定到版本标签；`.sig` 正文写入 `signature` 字段。草稿重试不会并发覆盖另一平台的清单。

## 正式发布

确认草稿及安装体验后，在 master 运行 `Publish verified release`，输入草稿的 `vX.Y.Z`。工作流会拒绝同版/旧版发布、源提交不一致、清单与资产不一致、签名不符及缺失平台；不会修改已公开版本的资产。

GitHub 可能先为未公开草稿分配 `untagged-*` 占位标签。发布器优先按输入的正式标签查找；仅在不存在精确匹配时，接受名称、稳定版状态及完整源提交标记均匹配的唯一占位草稿，拒绝歧义，并在复验全部资产后设置正式标签。

成功后客户端入口为：

```text
https://github.com/KrisLee1/OriaSSH/releases/latest/download/latest.json
```

Release 草稿尚未公开时，该地址可以返回 404。第一份正式清单的版本若与已安装客户端相同，不会提示更新；客户端只接受更高的稳定版本。首次不含 Updater 或使用旧公钥的构建，需要手动安装兼容版本一次。

真实的连续版本下载、安装替换、重启和会话清理验收应使用隔离数据；不得连接用户真实 SSH 主机来测试更新。

## 首次欢迎与图标验收

欢迎界面应等待初始快照，语言、主题、外观、图标及窗口控制选择即时生效；完成或关闭后重启不再弹出，原选择继续保留。首次偏好的完成标记与各偏好独立保存。

Windows 图标需要核对运行中任务栏大小图标、重启后偏好，以及只更新指向本应用的快捷方式，不影响其他程序或启动参数。macOS 签名 `.app` 保留原 Finder 图标，运行中使用所选 Dock 图标，重启恢复保存的图标选择；不会把 Finder 自定义图标元数据写入签名包。Mac 回归会对独立 ad-hoc 签名 App 逐次运行严格 `codesign` 验证。

检查入口：

```sh
pnpm test
node --test scripts/check-update-secrets.node-test.mjs scripts/release/release.node-test.mjs
cargo test --locked --manifest-path tools/update-verifier/Cargo.toml
cargo test --locked --manifest-path src-tauri/Cargo.toml --lib application_icon::platform::tests
```

参考：[Tauri 更新签名与静态清单](https://v2.tauri.app/plugin/updater/)、[Tauri Action](https://github.com/tauri-apps/tauri-action)、[macOS CI 签名](https://v2.tauri.app/distribute/sign/macos/)、[Apple 应用专用密码](https://support.apple.com/en-us/102654)。
