# OriaSSH 使用指南

OriaSSH 通过可视化界面管理 SSH 隧道和远程服务，让你无需记忆复杂的转发命令，也能使用内网中的数据库、网页后台和开发环境。保存主机与转发后，日常通过界面连接、打开服务和查看状态；需要服务操作时，可使用配置好的命令按钮。

本指南面向首次配置和日常使用。你可以自己添加主机、导入已有配置，也可以让本机 Agent 配置转发或解释终端报错。首次使用 Agent 时，直接从[本机 Agent CLI](#使用本机-agent-cli)开始。下载安装说明见 [README](../README.md#下载与安装)；从源码运行或继续开发见[开发指南](DEVELOPMENT.md)。本指南对应 [OriaSSH 2.1.0](releases/v2.1.0.md)。

项目介绍：[简体中文](../README.md) · [繁體中文](readme/README.zh-TW.md) · [English](readme/README.en.md) · [日本語](readme/README.ja.md) · [한국어](readme/README.ko.md) · [Deutsch](readme/README.de.md) · [Français](readme/README.fr.md) · [Русский](readme/README.ru.md)

## 目录

- [开始之前](#开始之前)
- [认识主机、转发和服务](#认识主机转发和服务)
- [第一次连接远程服务](#第一次连接远程服务)
- [使用现成配置](#使用现成配置)
- [日常使用](#日常使用)
- [使用本机 Agent CLI](#使用本机-agent-cli) · [能力清单](#agent-cli-能力清单)
- [选择 L、R 还是 D](#选择-lr-还是-d)
- [添加和管理 SSH 主机](#添加和管理-ssh-主机)
- [创建和管理转发](#创建和管理转发)
- [场景一：访问服务器上的网页或数据库（L）](#场景一访问服务器上的网页或数据库l)
- [场景二：让服务器访问本机开发服务（R）](#场景二让服务器访问本机开发服务r)
- [场景三：通过 SSH 代理访问多个服务（D）](#场景三通过-ssh-代理访问多个服务d)
- [场景四：共享 IP，只分配一个 SSH 端口](#场景四共享-ip只分配一个-ssh-端口)
- [预设远程命令](#预设远程命令)
- [VNC 远程桌面](#vnc-远程桌面)
- [本地与 SSH 交互终端](#本地与-ssh-交互终端)
- [服务状态、健康检查与启动并连接](#服务状态健康检查与启动并连接)
- [配置导入与导出](#配置导入与导出)
- [后台运行、重连与自动启动](#后台运行重连与自动启动)
- [应用图标](#应用图标)
- [升级与配置备份](#升级与配置备份)
- [查看状态与排查问题](#查看状态与排查问题)
- [当前功能边界](#当前功能边界)

## 开始之前

首次打开时，可在欢迎设置中选择语言、主题、浅色或深色模式、应用图标及窗口按钮样式和位置；外观选择即时生效。「开启 CLI」和「添加 Skill」在新工作区默认选中。第三行直接显示安装目录，可点击右侧「更改目录」选择其他位置。完成欢迎设置后安装，默认位置为 `~/.agents/skills/oriassh/SKILL.md`。可单独取消添加 Skill，关闭 CLI 也会跳过安装。之后可在「设置 → 通用」调整外观，在「设置 → Agent 访问」管理 CLI 和 Skill。当前版本与功能记录见 [README](../README.md#版本记录)。

准备好以下信息：

| 信息               | 用途                       | 示例                      |
| ------------------ | -------------------------- | ------------------------- |
| SSH 主机地址和端口 | 建立 SSH 连接              | `ssh.example.com:22`      |
| SSH 用户名         | 登录服务器                 | `devuser`                 |
| 认证方式           | 密码、私钥或系统 SSH Agent | 选择本机私钥文件          |
| 服务地址和端口     | 指定实际要访问的服务       | 服务器的 `127.0.0.1:3000` |

需要有可访问的 SSH 服务器和相应账号权限；网页和数据库还需要浏览器或对应客户端。OriaSSH 自带 VNC 客户端。不清楚服务器信息或服务端口时，请向管理员确认，不必先学习 SSH 命令。

文中的域名、IP、用户名和端口均为示例，请替换为自己的配置。转发示例假设对应服务已经启动；OriaSSH 默认只建立转发。服务命令和内置模板可操作已安装的软件，使用前仍需确认服务器上的程序、路径与权限。

**SSH 端口与服务端口是两回事。** SSH 端口用于建立加密隧道，服务端口用于选择隧道另一端要连接的服务。SSH 登录成功后，转发还需要服务器允许，并且目标服务可从相应一侧访问。

## 认识主机、转发和服务

| 项目 | 保存什么 | 日常怎么用 |
| --- | --- | --- |
| **SSH 主机** | 服务器地址、SSH 端口、用户名、认证方式和跳板路线 | 测试连接、创建转发或打开 SSH 终端 |
| **转发** | 通过哪台 SSH 主机、入口端口和目标服务地址 | 启动后用浏览器或客户端访问；停止时断开这条隧道 |
| **服务模板** | 启动、停止、状态等命令，以及可选的检查设置 | 关联 SSH 主机后可直接执行，可通过画布创建 L 转发，也可从 D 转发表单关联 |

同一台主机可以创建多条转发；同一个服务模板也可以被多条转发复用。这里的「服务模板」是保存好的操作配置，服务器上实际运行的程序仍由远端系统管理。

添加主机后，连接图会立即显示卡片。标题栏的加号在这台主机上添加服务。已有 R 和 D 转发逐条显示在服务下方。主机菜单提供详情和日志。

服务设置包含独立的端口字段，与命令参数分开。从服务连线创建的 L 转发沿用服务外观和目标端口。服务端口变化会同步已有绑定规则的保存配置，现有连接需手动重连。D 可在编辑器选择多个服务，SOCKS 监听端口独立设置。D 卡片 IP 下方的服务图标用于选择 Chrome、Edge 或 Firefox 代理浏览器访问对应服务。不支持 Safari。

点击顶栏放大镜，输入主机、服务名或端口。点击搜索结果可直接定位到对应的卡片。底部提供缩放和适应画布，文件、终端和设置从顶栏打开。

## 第一次连接远程服务

下面以浏览器访问服务器上已经运行的网页为例。假设管理员告知：SSH 地址为 `ssh.example.com`，端口 `22`，用户名 `devuser`，网页在服务器的 `127.0.0.1:3000`。

1. **添加主机**：点击「添加主机」，填写 SSH 地址和端口，从「默认 SSH 凭证」选择账号。可从旁边的「SSH 凭证管理」新建账号凭证，也可以添加从已有 SSH 配置发现的主机。
2. 在刚添加的主机卡上点击「＋」，添加名为「开发网页」的服务，端口填 `3000`，协议选 **HTTP**。在服务卡与「此电脑」之间拖线，创建属于这张服务卡的 L 转发。
3. 点击服务卡上的 L 标签，编辑转发。本机监听地址填 `127.0.0.1`，选择固定端口并填 `13000`。目标地址填 `127.0.0.1`，目标端口沿用服务卡的 `3000`。
4. **保存并启动**：按提示完成认证，首次连接时与管理员核对主机指纹；使用跳板时逐跳核对。
5. **打开网页**：规则显示「监听中」后点击「打开服务」，或在本机浏览器打开 `http://127.0.0.1:13000`。应看到远端网页；如果打不开，按[排错表](#查看状态与排查问题)检查目标服务。

这里有两个 `127.0.0.1`：本机监听指你的电脑，L 的目标指 SSH 服务器。`13000` 是你在本机使用的端口，`3000` 是服务器上网页的端口，不需要改成一样。

规则会被保存，下次直接启动即可，不用重新填写命令。多台服务器或多个服务可按同样方式分别创建规则。

## 使用现成配置

如果管理员或同事已经准备好 OriaSSH JSON 配置包，可以从这里开始：

1. 打开「设置 → 配置文件 → 导入配置」，选择文件，先预览要使用的主机和规则，再确认导入。详细选项见[配置导入与导出](#配置导入与导出)。
2. 在连接图打开主机卡的编辑窗口，检查地址、当前账号和认证方式。配置包不附带保存的认证密码或私钥正文，本机私钥路径也需按当前电脑重新选择；需要时可使用自己的 SSH Agent。
3. 检查本机监听端口和目标地址，手动启动需要的规则，核对首次主机指纹。
4. 如包含服务模板，先核对命令和检查设置，再在服务详情中点击「核对并启用」。纯服务包可保留主机关联，启用后可在主机上直接执行，也可选择该主机的转发进行关联。

导入不会自动连接、执行服务命令或覆盖已有配置。已有的 SSH 访问权限仍然需要由管理员授予；获得配置文件本身不等于获得服务器权限。

## 日常使用

| 要做的事 | 界面操作 |
| --- | --- |
| 使用一个远端服务 | 在连接图打开转发浮卡并启动已保存的规则，等待「监听中」，再打开服务或使用对应客户端 |
| 同时使用多台服务器上的服务 | 在连接图分别启动所需规则，或用顶栏的「全部开启」启动所有规则 |
| 执行配置好的服务操作 | 打开该转发的服务菜单，选择启动、停止、状态等动作；按需确认并完成认证 |
| 查看服务是否就绪 | 从转发服务菜单进入服务操作面板，在「状态与健康检查」中运行已配置的检查 |
| 临时使用服务器命令行 | 从主机或转发操作打开 SSH 终端 |
| 暂时收起应用 | 关闭窗口，默认保持托盘或菜单栏后台运行 |
| 不再使用某条连接 | 停止对应转发；需要停止远端程序时，另行执行该服务的停止操作 |

服务操作需要先配置并关联模板，检查需要先配置探针。**转发的「停止」用于断开隧道，服务的「停止」用于操作远端程序，两者分别控制。** 完全退出应用会清理所有 SSH 会话；通过专用终端运行的前台程序还需注意[终端关闭行为](#本地与-ssh-交互终端)。

## 使用本机 Agent CLI

安装后可以直接告诉本机 Agent「用 OriaSSH 列出主机」或「用 OriaSSH 为开发机添加一个转发」。Windows 安装程序自动注册用户 PATH，macOS 若选用发布页提供的 PKG，会同时安装应用和终端命令。打开新终端或重新打开 Agent 即可输入 `oriassh`。用 DMG 将应用拖入「应用程序」后，OriaSSH 首次启用 CLI 时也会尝试注册命令；若系统目录需要管理员权限，在「设置 → Agent 访问」点击「启用终端命令」，完成系统授权即可。

「Agent 活动」空白面板从上到下显示「开启 CLI」「添加 Skill」和「提示词」。在活动面板或「设置 → Agent 访问」点击「复制提示词」，将「使用 oriassh 做……」粘贴到本机 Agent 的对话里，把省略号换成要做的事。打开「开启 CLI」开关后可复制提示词或添加 Skill。Skill 添加成功后，两处均收起提示词，并提供「更改目录」和「移除」。移除成功后会重新显示提示词。当应用内置 Skill 有更新且已安装的文件仍是 OriaSSH 写入的原版时，两处都会显示「更新」，点击即可在原目录更新。若 Skill 文件已被修改，OriaSSH 会保留文件并提示路径。

「添加 Skill」是可选操作，可帮助 Agent 根据任务判断何时使用 OriaSSH。默认安装到 `~/.agents/skills/oriassh/SKILL.md`，也可以选择 Agent 会读取的其他 Skills 目录。安装后可在设置中更改目录，OriaSSH 校验新副本后会清理旧位置中由它安装且未修改的副本。若 Agent 尚未发现 Skill，请重新打开 Agent。

```sh
oriassh help
oriassh help config
oriassh --agent Codex host list
oriassh --agent Codex capabilities
```

Agent 应在每次业务调用带上自己的显示名称，也可在其进程环境设置 `ORIASSH_AGENT_NAME`。不同名称分别生成本机签名身份。「Agent 活动」据此显示发起者、请求和任务。名称由工具提供，共用操作系统账号且能读取相同私有密钥的进程可以使用同一身份。

首次接入时，CLI 会在 JSON 响应的 `avatarSuggestion` 字段中建议 Agent 设计自己的 SVG 头像。默认图标可直接使用，跳过建议即可继续当前操作。想使用自定义头像时，在同一身份下执行 `oriassh --agent Codex icon set --file avatar.svg`，或用 `--file -` 从标准输入提交。设置、授权提醒和活动任务会显示该图标；再次提交即可替换，`oriassh --agent Codex icon clear` 恢复默认图标。使用带 SVG 命名空间的静态图形，最大 32 KiB，支持路径、基本形状和本地渐变。`oriassh help icon` 包含最小示例。

新工作区默认启用本机 CLI。新身份的软件配置和 SSH 操作都采用「仅高风险询问」。首次使用 SSH 主机时，桌面显示目标主机、账户及跳板路线。列出或添加主机记录只修改工作区。用户在「设置 → Agent 访问」管理已接入身份，也可在主机编辑器核对这台主机的授权。远程文件另外检查授权目录。

「软件配置权限」管理工作区配置、画布和主题。`config list` 列出工作区的配置名称和 ID。「SSH 主机权限」管理实际登录账户、直接执行命令、交互终端、项目和文件、传输及服务与转发运行。

直接输入 `oriassh`、`oriassh help`、`oriassh --help` 或 `oriassh -h` 均可离线查看相同的命令索引。用 `oriassh -V` 或 `oriassh --version --json` 查看版本。仅输入命令组名（例如 `oriassh forward`）也会显示该组帮助。`oriassh task --help` 显示开发任务命令，`oriassh help --json` 输出机器可读的命令索引。业务命令默认等待桌面审批、认证和执行完成。等待状态写入标准错误，最终 JSON 写入标准输出。用户在 OriaSSH 处理提醒后，原命令自动继续。Agent 工具返回运行中的会话句柄时，应继续读取同一会话。若要立即拿到回执，在命令组前加 `--no-wait`，例如 `oriassh --agent Codex --no-wait host list`。此模式下退出码 2 表示尚在进行；首次接入只返回接入请求时，获准后需再提交原命令。桌面未运行时，业务命令会尝试唤起随包安装的 OriaSSH。`desktop_access_denied` 表示当前进程无法访问本机通信端点。

也可以使用 `--profile dev`。如需显式命名并核对短码，可运行 `oriassh --profile dev pair --name Dev`。下面示例使用该 profile，也可换成自己的 `--agent 名称`。需要在工具间隔离密钥存储时，可使用 `ORIASSH_AGENT_KEY_DIR`。桌面会保护其启动环境指定的身份目录和应用工作区。本机文件写入、删除及上传下载都会检查相应路径；传输整个父目录时也会检查是否包含受保护目录。使用自定义身份目录时，请让桌面和 CLI 使用同一设置。

设置「创建主机 → 每次询问」，并开启服务配置和转发配置后，可用下面的 `setup.json` 一次添加主机、端口服务及关联的本地转发。

```json
{
  "host": { "name": "开发机", "address": "dev.example.com", "user": "dev", "port": 22 },
  "service": { "name": "网页预览", "port": 8888 },
  "forward": {
    "name": "开发预览", "kind": "L",
    "bindAddress": "127.0.0.1", "bindPort": 0,
    "targetHost": "127.0.0.1", "targetPort": 8888
  }
}
```

```sh
oriassh --profile dev config preview --file setup.json --json
oriassh --profile dev config apply --plan <planId> --json
```

预览返回变更内容、拟建对象的 ID 及 `planId`。同一计划可安全重试。提交成功后，整组配置一起出现在画布中，转发保持停止。新主机需由用户开放后才出现在该 Agent 的列表中。CLI 也可通过 `--file -` 从标准输入读取草稿。

- **已有对象**。用 `host list`、`service list`、`forward list` 查询可见资源。草稿顶层指定 `hostId`，已有服务或转发在对应对象里指定 `id`。例如 `{"hostId":"…","host":{"name":"测试机"}}` 修改显示名。新建 L 转发时，用 `forward.serviceId` 指定所属服务，或在同一份草稿中创建服务和转发。L 的目标端口或 R 的远端监听端口须与关联服务匹配。D 使用回环监听，可在转发草稿中用 `forward.serviceId` 追加同一主机上的服务，各服务使用自己的端口。要一次设置已有 D 转发的全部关联，提交 `{"hostId":"HOST","forward":{"id":"FORWARD","serviceIds":["SERVICE_A","SERVICE_B"]}}`。空数组表示解除所有关联。
- **删除主机、服务或转发配置**。运行 `oriassh help delete` 查看三种草稿和提交步骤。用 `config list` 查找所属主机及资源 ID。草稿格式为 `{"hostId":"…","delete":{"kind":"forward","id":"…"}}`。`kind` 可以是 `host`、`service` 或 `forward`。删除主机时两个 ID 都填主机 ID。用 `config preview --file draft.json` 查看关联影响，再用 `config apply --plan PLAN_ID` 提交，按当前删除权限执行或在桌面确认。删除服务配置会同步停止并删除属于这张卡的本地转发（L）。迁移旧工作区时，可在同一主机上按本地目标和唯一服务端口确认的旧 L 会写入对应卡片。旧 L 若仍被同一主机上的另一张卡明确引用，会保留到最后一张引用它的卡被删除。预览列出将删除的转发，以及会失去这些关联的其他服务。R/D 和无关的 L 规则保留。无法确定归属的旧 L 会保留，可在转发编辑器中选择所属服务，或按规则 ID 单独预览并确认删除。旧工作区首次迁移前会备份为同目录下的 `connections.pre-single-host-services.json`。正在执行的服务动作或服务终端需要先结束。
- **授权**。顶栏的「Agent 活动」显示当前活动身份数，点击可逐项处理。常驻 toast 上也可直接选择「始终允许」「本次允许」或「拒绝」。划走提醒后，该项仍在顶栏列表。「始终允许」更新对应的权限设置，可从设置或对应主机修改。配对短码、未提交的预览及尚待批准的计划有效期为五分钟。审批过期后需重新申请。
- **结果**。退出码 0 表示本次查询、预览或操作成功，2 表示操作尚在进行或等待桌面用户，1 表示失败、拒绝、取消或过期。用 `operation list` 找回自己的操作 ID，再用 `operation status ID` 立即查询。`operation wait ID` 和 `task wait TASK_ID ID` 默认最多等待 60 秒，可用 `--timeout 秒数` 指定正整数。到时仍在进行则返回最新状态、`waitTimedOut: true` 和退出码 2；可以继续用原 ID 查询。需要取消时另行执行 `operation cancel ID`。`stale_plan` 表示工作区或权限自预览后有变动，需要重新预览。普通操作的已完成回执在内存中保留最多五分钟。高频调用会优先淘汰最早的已完成回执，活动请求的配额单独计算。最近 64 次成功配置提交的回执按 Agent 保留，应用重启后仍可查询。
- **配置范围**。草稿支持手动主机的连接资料与跳板、服务端口与检查、执行身份，以及 L/R/D 转发的启动与重连策略。凭证管理、Agent 默认账户、首次指纹信任和服务执行开关通过桌面控制。SSH 配置来源的连接资料仍由原文件维护。

### Agent 权限预设和审批

在「设置 → Agent 访问」选中 Agent，即可更改「默认审批方式」。新 Agent 默认「仅高风险询问」。一次选择同时设置软件配置、SSH 和此电脑的默认审批方式，已单独设置的权限优先。三处分别配置或使用旧版策略时，首页显示「已分别设置」。CLI 的 `capabilities` 返回对应的 `defaultPreset`，分别设置时返回 `null`。

需要为某个主机、账户或目录设置例外时，展开「高级」。在「SSH 操作权限 → 账户权限」选择主机和账户，可以调整账户准入、撤销记住的服务授权，或单独开启完全托管。开启托管前会显示实际账户和跳板路线。确认后，Agent 可以用该账户执行任意命令；显式操作规则继续生效。

| 模式 | 行为 |
| --- | --- |
| 逐项询问 | 操作按实际范围申请批准。 |
| 仅高风险询问 | 在已获准范围内自动完成常规操作。删除、对外监听、未核准的任意命令等操作需要批准。 |
| 只读访问 | 可读取策略允许的工作区信息以及获准的远端文件。 |
| 完全托管 | 在已获准的主机、账户及资源范围内，操作按权限自动执行。连接仍使用桌面保存的凭证和主机指纹。 |

在「默认权限」设定 SSH 操作默认值。统一设置使用这份默认值，按主机设置可在「主机权限」和「账户权限」添加操作例外。两种设置方式都可选择每台主机允许使用的账户和 Agent 默认账户。新增主机默认在首次申请访问时询问。选择自动显示后，主机会直接出现在 Agent 的主机列表中，SSH 连接前仍需核对账户。也可默认禁止访问，并在主机权限中单独开放。「恢复默认操作权限」将主机和账户的操作恢复为当前默认权限，保留准入、账户和授权目录。

```sh
oriassh --agent Codex capabilities
oriassh --agent Codex host list
oriassh --agent Codex host logins HOST_ID
oriassh --agent Codex capabilities HOST_ID --login LOGIN_ID
oriassh --agent Codex exec HOST_ID --login LOGIN_ID -- uname -s
```

`capabilities` 显示该 Agent 的软件配置、SSH 和本机策略。`software.configInventory` 和 `software.canvasInventory` 分别对应配置清单和画布清单。指定 `HOST_ID` 和可选的 `--login LOGIN_ID` 可查看生效权限、固定命令及服务动作例外。

省略账户时优先使用该 Agent 在此主机的默认账户。未设默认账户且只有一个可用于登录目标主机的账户时，自动使用它。有多个可用账户时，可用 `host logins HOST_ID` 查看 ID，再通过 `--login LOGIN_ID` 选择。`host logins` 的 `currentLoginId` 显示省略参数时会使用的账户，`defaultLoginId` 显示已设定的默认账户。主机列表中的 `accountSelectionRequired: true` 表示需要先选账户，再用 `capabilities HOST_ID --login LOGIN_ID` 查看该账户的权限。仅供跳板使用的账户不参与选择。

需要操作批准、凭证或指纹时，可在桌面处理后沿用原操作 ID 继续。用户设为禁止的范围会直接拒绝。将身份的软件配置、SSH 默认或此电脑预设切到「逐项询问」或「只读访问」后，新身份须先经桌面批准。

打开终端、操作文件、打开项目任务以及上传或下载时，可以在命令末尾加 `--login LOGIN_ID`。跨主机传输分别用 `--source-login LOGIN_ID` 和 `--target-login LOGIN_ID` 选择两端账户，并同时核对来源账户的「从主机下载」和目标账户的「上传到主机」。项目任务后续操作沿用打开时的账户。

### 在此电脑上使用 Agent CLI

在「设置 → Agent 访问 → 此电脑」设定本机准入、操作模式和单项命令、终端及文件权限。SSH 主机的操作模式与可用账户在「SSH 操作权限」单独管理。新建 Agent 的「访问此电脑」默认为「每次询问」，符合单项规则的本机操作需要逐次审批。允许任意命令或终端实际执行后，相应操作以 OriaSSH 所在的系统账户运行。

```sh
oriassh --agent Codex capabilities local
oriassh --agent Codex file list local /absolute/project
oriassh --agent Codex file read local /absolute/project/report.txt
oriassh --agent Codex exec local --cwd /absolute/project -- /usr/bin/printf '%s\n' ready
oriassh --agent Codex terminal open local
```

在 Windows PowerShell 中，用盘符开头的绝对路径指定本机目录和文件。把下例的目录替换成已授权的项目目录。直接执行命令时使用 `.exe` 的绝对路径，内置诊断 `whoami` 可直接使用。Agent 的本机项目目录授权接受本地盘符路径，当前不接受 UNC 共享路径（例如 `\\server\share`）。

```powershell
$project = 'C:\Projects\Demo'
oriassh --agent Codex file list local $project
oriassh --agent Codex exec local --cwd $project -- "$env:SystemRoot\System32\whoami.exe"
```

本机文件操作需要同时具备该操作的权限和目标目录的授权。项目授权目录用于选择允许 Agent 开展开发工作的路径。上传和下载仍分别检查传输权限。本机直接命令使用程序的绝对路径，内置诊断可直接用命令名。通过 CLI 打开的本机终端可通过会话 ID 读取、预填、执行和关闭，也可从桌面接管。读取已显式分享的本机终端命令历史时可继续用 `terminal history`。

### Agent CLI 能力清单

下表列出 OriaSSH 2.0 的 CLI 操作。要看一个具名 Agent 实际可用的范围，使用同一名称执行 `oriassh --agent Codex capabilities` 和 `oriassh --agent Codex host list`。前者显示 Agent 的软件配置及 SSH 策略，后者列出该 Agent 可见的主机。需要核准的操作会返回操作 ID。

| 能力 | Agent 可以做什么 | 限制或桌面专属操作 |
| --- | --- | --- |
| 身份与发现 | 使用名称接入、选择已有 profile、设置或清除自己的静态 SVG 图标，查看帮助、能力和可见资源 | 用户管理身份接入、能力开关和主机可见范围 |
| 画布 | 用 `canvas list` 列出卡片和连线，查询和移动「此电脑」及已授权布局的主机卡片，查询、摆放或重置转发线两端的连接点 | 「始终允许整理画布」对同一 Agent 的所有已开放卡片和连接点生效，换卡片或坐标均可直接整理。视口缩放和平移由用户操作 |
| 主机配置 | 添加已发现的主机、创建和编辑手动主机、配置连接地址和跳板、修改外观、申请删除；用 `host test` 测试已有 SSH 连接 | 连接变更、凭证输入和主机指纹由桌面复核 |
| SSH 账户 | 用 `host logins` 列出允许使用的身份，在 `forward start`、`host test`、`exec` 或 `terminal open` 中通过 `--login` 选择身份 | 用户在桌面设置允许的身份和 Agent 默认账户 |
| 服务 | 配置端口、协议、外观、已关联的 SSH 身份、自定义检查和服务动作。可运行已启用的命令与终端动作，或用 `service connect` 启动并连接 | 自定义探针和组合启动在桌面复核。服务执行开关仍由用户管理 |
| 打开服务 | 诊断转发按钮，打开运行中转发的服务，或用 `service open ID --host HOST` 直接打开已保存的服务 | 按主机的「打开服务」权限执行。网页交给浏览器，VNC 在 OriaSSH 窗口中打开，数据库协议交给系统关联的客户端 |
| 代理浏览器 | 用 `forward open-browser` 打开动态转发的空白代理窗口，用 `service open --browser` 打开已关联的服务 | 「打开代理浏览器」按 SSH 主机设置。Windows/macOS 支持已安装的 Edge、Chrome 和 Firefox |
| 转发 | 查看、配置、申请删除和启动 L/R/D 规则，设置外观、自动连接与重连策略，读取失败、重试和健康状态，停止该 Agent 启动的转发 | 反向转发和非回环监听遵循原有确认规则。带远端命令规则的完整编辑在桌面进行 |
| 远程文件 | 在授权目录列目录、分块读文件、新建文件与目录、按版本覆盖、同目录重命名 | 读写沿用主机及目录权限。重命名经桌面复核，目标已存在时返回冲突 |
| 文件传输 | 上传、下载、两台远程主机间复制，查询进度，暂停、恢复或取消该 Agent 的现有任务 | 同名冲突和应用重启后恢复旧队列记录由桌面处理 |
| 命令 | 用 `exec HOST [--login LOGIN_ID] -- PROGRAM ARG …` 发起一次非交互命令 | 返回该次命令的输出及退出状态，按实际账户和直接命令规则审批 |
| 终端 | 打开或加入终端分栏，读取内容、预填命令、发送输入和关闭会话 | 按会话实际账户、归属及终端操作权限判定，用户可接管当前会话 |
| 项目目录 | 打开已授权目录，连续编辑、隔离构建和测试、取回产物 | 首次使用可申请目录。删除需核对清单，超出目录范围需重新授权 |
| 主题 | 列出主题、读取主题 JSON、创建、编辑和删除自定义主题，切换桌面主题 | 每种修改受软件配置权限约束 |
| 操作回执 | 查询、等待、取消自己的操作，查看、结束自己的开发任务 | 密码、私钥和口令不通过 CLI 返回。授权、输入凭证、信任指纹及用户接管均由桌面处理 |

VNC 图形桌面控制、工作区导入导出和应用更新也没有专用 Agent CLI 命令。已获准的远程 shell 可以在 SSH 账号权限内运行程序，和上表的 OriaSSH 专用命令分别受控。

在主机权限页点「应用到全部主机」，可将当前主机的 SSH 开放状态、子项权限和读写目录复制给同一 Agent 的其他现有主机。确认框显示目标数量及访问范围会扩大的主机；目标范围或策略变化后，需要重新预览。画布布局可单独控制，SSH 关闭后仍可按画布权限整理卡片和连接点。

### 通过 CLI 使用服务模板

`oriassh service template list` 离线列出桌面的全部内置模板。`show` 显示默认端口、来源、命令、执行模式及检查设置。以 DeepSeek Harness 为例，从 `config list` 取得已保存的主机 ID，替换下例中的 `HOST_ID`。预览后用返回的 `planId` 替换 `PLAN_ID`。

```sh
oriassh service template show dsh
oriassh service template draft dsh --host HOST_ID --port 13081 > dsh.json
oriassh --agent Codex config preview --file dsh.json
oriassh --agent Codex config apply --plan PLAN_ID
```

Windows PowerShell 5.1 和 PowerShell 7 都可以使用上面的 `>` 将草稿写到文件，再用 `config preview --file dsh.json` 预览。CLI 的 JSON、SVG 和终端命令文本输入接受 UTF-8（可带 BOM）和带 BOM 的 UTF-16LE。通过 `file write` 或 `task write` 写入二进制文件时，将原文件路径传给 `--file` 即可上传原始字节。

导入已有服务时，使用 `oriassh service template draft dsh --host HOST_ID --service SERVICE_ID > dsh.json`，然后执行同样的预览和应用命令。预览包含原有与替换后的动作、状态及健康检查。当 Agent 尚无权访问全部关联主机时，旧命令和检查仅在桌面预览中显示。应用前在桌面核对本次替换。已有端口、关联转发、SSH 身份和执行开关继续使用；原端口为空时取模板默认值。名称、分类、图标和颜色按模板更新。

新建服务或导入模板都沿用配置服务和服务命令权限。默认名称、端口和外观可在草稿中修改。systemd 模板可用 `--resource UNIT` 指定单元名。结构化启动命令可用 `--executable /绝对路径/程序` 指定远端执行文件；如果程序依赖 Node 等解释器，解释器也需要能从远端 SSH 环境找到。

新服务的执行开关默认关闭。在服务卡片选择「核对并启用」可查看命令和目标主机。`service list` 的 `executionEnabled` 显示当前开关。CLI 创建的 DSH 使用可视化命令输出，在前台运行 `dsh --profile web --host 127.0.0.1 --port 13081`，超时为 0（不限时）。使用 `oriassh --agent Codex --no-wait service run SERVICE_ID --host HOST_ID --action start` 可先取得回执，再用同一身份执行 `operation status OPERATION_ID`。在桌面编辑已有服务时，也可从「模板导入」选择 DeepSeek Harness；桌面模板的前台启动使用专用终端。

### 通过 CLI 添加发现的 SSH 主机

用 `host add` 添加本机 SSH 配置中已发现的主机。知道 `Host` 别名时可直接指定，例如 `dev`。创建权限为「允许」时立即保存，并返回 `result.hostId`。创建权限为「每次询问」或省略别名时，桌面会显示可选候选。

```sh
oriassh --agent Codex host add dev
```

需要选择时，在「Agent 活动」或授权提醒中选择主机并批准，再等候 `result.items`。应用会保存 SSH 配置来源和 ProxyJump 路线。指定别名和桌面选取两种方式都只保存记录。桌面选取的回执只包含所选记录的名称和 ID。随后可用 `host request` 申请使用这台 SSH 主机。

### 通过 CLI 切换 SSH 凭证

先用 `host list` 查找已开放的 `HOST_ID`。`host logins` 返回该 Agent 可用的 SSH 身份。将目标身份的 `id` 用作 `LOGIN_ID`。

```sh
oriassh --agent Codex host logins HOST_ID
oriassh --agent Codex host test HOST_ID --login LOGIN_ID
oriassh --agent Codex exec HOST_ID --login LOGIN_ID -- uname -s
```

账户允许名单和 Agent 默认账户由桌面用户编辑。目录和执行权限按实际 SSH 账户与路线核对。已打开的终端沿用会话实际登录的账户。`terminal last HOST_ID --login LOGIN_ID` 读取所选账户在当前标签页的最近一条已完成命令。

`service run`（含 `exec HOST --service`）及 `service open ID --host HOST` 支持在末尾加 `--login LOGIN_ID`。服务固定了执行账户时，使用该账户并核对授权。`service connect ID --via FORWARD_ID --login LOGIN_ID` 为转发选择账户。服务未固定执行账户时，服务动作也使用此次指定的账户。打开已运行的转发时，沿用实际连接的账户。

### 通过 CLI 打开转发服务

服务按主机添加。例如「打开 1034 的 VNC」，先在 `config list` 中找到 1034，再从 `hostId` 属于这台主机的服务中找到 VNC 卡片。其他主机上的同名卡片有各自的服务 ID。该卡只有一条匹配的本机回环 L 转发时，直接运行 `service open SERVICE_ID --start-forward`。同一卡片配置了多条转发时，从它的 `startForwardIds` 选择并传入 `--via FORWARD_ID`。查询配置使用软件清单权限，打开时按目标账户和路线审批。

对已开放的主机，可用 `service list` 查看 `forwardIds` 和协议，也可用 `forward list` 查找转发。若要查看转发上的按钮为何不可用，运行 `forward status FORWARD_ID`。返回的 `openServiceButton` 包含 `visible`、`enabled`、`reason` 和 `hint`，可区分未设协议、转发未监听、配置待重连、R 转发只在远端回环监听，以及需使用代理浏览器的 D 转发。

如果原因是 `service_protocol_required`，确认应用实际使用的协议，再用 `config preview --file -` 提交下列草稿，并用返回的 `planId` 传给 `config apply --plan PLAN_ID`。

```json
{"hostId":"HOST_ID","forward":{"id":"FORWARD_ID","serviceProtocol":"http"}}
```

L/R 转发的 `serviceProtocol` 可设为 `http`、`https` 或 `vnc`，设为 `null` 清除。只改协议无需重新连接。服务卡片自身的协议使用 `{"hostId":"HOST_ID","service":{"id":"SERVICE_ID","directProtocol":"https"}}`，支持 HTTP、HTTPS、VNC、PostgreSQL、MySQL、MongoDB、Redis 和 Redis TLS，设为 `null` 恢复自动选择。直接打开服务也需要填写服务端口。两项可各自修改。`config list` 会显示已保存的值。

以 Gitea 为例，使用已保存的本机回环 L 转发时，可以在同一操作中等待监听就绪并打开页面。已有监听会直接复用。如果当前还没有主机访问权限，可先用 `config list` 查找保存的主机和服务 ID。

```sh
oriassh --agent Codex service open SERVICE_ID --via FORWARD_ID --start-forward
```

使用 `--start-forward` 时，服务只有一条匹配的本机回环 L 转发即可省略 `--via`。可以再加 `--login LOGIN_ID` 指定本次使用的账户。单独启动转发时，同样可用 `oriassh --agent Codex forward start FORWARD_ID --login LOGIN_ID`。

旧配置中的独立转发可用 `forward open FORWARD_ID`。地址和端口来自实际监听，自动分配的本机端口也可直接使用。VNC 服务使用同样的打开命令。对于已知用途是 VNC 的独立转发，即使未保存服务协议，也可在监听就绪后运行 `oriassh --agent Codex forward open FORWARD_ID --vnc`。它会在 OriaSSH 内置窗口打开本次连接，成功回执包含 `"client":"oriassh"`。认证和图形操作在该窗口内完成。

`service list` 的 `openProtocolByHost` 显示每台主机上服务直连使用的协议。HTTP 和 HTTPS 使用默认浏览器，PostgreSQL、MySQL/MariaDB、MongoDB、Redis 和 Redis TLS 使用系统为对应协议注册的客户端。通过固定转发打开时，优先采用该转发已保存的协议。网页服务通过 SOCKS5 打开时，可用 `service open SERVICE_ID --via FORWARD_ID --browser firefox` 指定代理浏览器。

首次打开已配置的服务时，审批卡显示主机、账户、打开方式及需要启动的转发。有多个可选账户时，在同一张卡中选择。「本次允许」仅对当前操作生效。默认策略下可用「允许并记住此主机和账户」记住同一 SSH 路线上已配置服务的打开权限，以及为这些服务启动必要的本机回环转发。其他命令和目录访问继续核对各自权限。可在「高级 → SSH 操作权限 → 账户权限」单独撤销服务授权。在「高级 → SSH 操作权限 → 转发与服务」可设置单项的「打开服务」。若返回操作 ID，可用 `operation wait` 查看结果。`completed` 表示打开请求已交给 OriaSSH 的 VNC 窗口、浏览器或相应协议的客户端。实际连接和认证状态由对应窗口显示。仅在远端回环监听的 R 转发没有可直达的服务入口。

### 通过 CLI 使用代理浏览器

先启动 D 转发并等待其启动操作返回 `completed`。以下命令分别打开空白代理窗口和已关联服务的 HTTP 或 HTTPS 网页。要打开指定服务，先在桌面把该服务关联到 D 转发。

```sh
oriassh --agent Codex forward open-browser D_FORWARD_ID --browser chrome
oriassh --agent Codex service open SERVICE_ID --via D_FORWARD_ID --browser chrome
```

浏览器可选 `edge`、`chrome` 或 `firefox`。有且只有一条已监听、可用的关联 D 转发时，可以省略 `--via`。目标网页使用服务保存在 SSH 服务器上的端口，浏览器使用转发实际监听的 SOCKS5 地址。审批会显示浏览器、代理地址和拟打开的网页。「打开代理浏览器」在 SSH 主机权限中单独设置，沿用桌面的浏览器专用配置目录，与日常浏览器和系统代理分离。

### 通过 CLI 移动主机卡片

先用 `canvas list` 取得画布卡片 ID。以下示例中的 `HOST_ID` 代表该 ID。

```sh
oriassh --agent Codex canvas get HOST_ID
oriassh --agent Codex canvas move HOST_ID -430 60
```

坐标表示卡片左上角在画布中的位置，向右、向下为正，与窗口缩放和平移无关。移动成功即保存，用户仍可手动拖动。新直接接入的身份默认可请求移动。在「设置 → Agent 访问 → 通用功能权限 → 画布布局」可分别设置「主机卡片与连接点」和「此电脑卡片布局」。

「查看画布」控制读取卡片与连接点的位置，布局权限控制移动。可只允许查看并禁止移动。移动需要审批时，提醒会显示目标坐标。选择「始终允许整理画布」会记住该 Agent 当前已开启的画布功能，同时放行同一 Agent 正在等待的其他布局调整。「本次允许」只批准当前调整。新 Agent 查询画布清单也可以单独申请。可随时在画布布局设置中改回询问或关闭。正在手动拖动的卡片会等用户松手后才接受下一次移动请求。在「此电脑」卡片上拖动单个连接点时，主机端保持原侧；移动整张卡片时，主机端才会按两张卡片的相对位置重新选边。

### 通过 CLI 整理画布

告诉 Agent「把开发机排到左侧，数据库排到右侧，整理连接线」。Agent 可先用 `canvas list` 查出卡片和转发线的 ID，读取卡片的坐标和尺寸，再安排卡片及转发线的两端。

```sh
oriassh --agent Codex canvas list
oriassh --agent Codex canvas local get
oriassh --agent Codex canvas local move 0 0
oriassh --agent Codex canvas move HOST_ID -480 80
oriassh --agent Codex canvas port set HOST_ID RULE_ID local left 0.35
oriassh --agent Codex canvas port set HOST_ID RULE_ID host right 0.65
oriassh --agent Codex canvas port get HOST_ID RULE_ID host
oriassh --agent Codex canvas port reset HOST_ID RULE_ID host
```

`local` 表示此电脑一端，`host` 表示主机一端。偏移从上或从左起算，范围 0 到 1，`0.5` 为边的中点。本机端沿用画布的连接点避让。重置一端即可恢复其自动布局。移动本机使用「此电脑卡片布局」，转发线两端使用所属主机的「主机卡片与连接点」。

### 通过 CLI 设置主机外观和服务命令

下面的草稿可交给 `config preview --file draft.json`，预览后用 `config apply --plan PLAN_ID` 应用。实际 ID 从 `config list` 取得，主机、服务和转发都可单独提交外观修改。

```json
{
  "hostId": "HOST_ID",
  "host": { "appearance": { "icon": { "kind": "builtin", "value": "database" }, "color": "#367AB1" } },
  "service": {
    "id": "SERVICE_ID",
    "appearance": { "icon": { "kind": "builtin", "value": "gitea" }, "color": "#67ad98" },
    "commands": [
      { "id": "os", "kind": "status", "label": "查看系统", "command": "uname -s", "timeoutSecs": 15, "successCodes": [0], "confirm": true }
    ]
  },
  "forward": { "id": "FORWARD_ID", "appearance": { "color": "#58b9c8" } }
}
```

`oriassh config icons` 和 `oriassh host icons` 均可离线列出内置图标。也可使用 `{"kind":"emoji","value":"🖥️"}`。颜色采用 `#RRGGBB`。新建时会按名称、常用端口和资源类型补全外观，关联服务的新转发优先沿用服务外观。编辑时省略的字段保留原值，设为 `null` 可单独清除图标或颜色。

服务动作按 ID 新增或替换，其他动作保留。命令正文支持多行脚本，`kind` 支持 start、stop、restart、status、logs 和 custom。新动作使用 `confirm: true`。删除使用 `"removeCommands": ["os"]`，桌面会列出待删除 ID。仍被服务控制配置引用的动作须先解除引用。编辑服务动作需要在所属主机获得「服务配置」和「配置服务命令」权限。保存后可在服务编辑器查看，实际执行仍使用原有开关和授权。

「Agent 活动」在顶栏直接显示当前操作，例如「正在读取文件」「正在启动转发」或「等待确认」。在主机上执行命令时显示该主机的图标，启动服务时显示该服务自己的图标和颜色。操作文字和进度随实际状态更新。点开后，标题旁的设置图标直接进入「Agent 访问」。每个活动中的 Agent 占一行，徽标显示身份数。CLI 接口开启时，所有命令都会报告公开的命令名称，包括帮助、离线模板、列表、预览、状态和等待。配对前使用通用 CLI 名称。关闭 CLI 进程会清除该调用，已提交并继续执行的后台操作按自身状态显示。创建主题、保存主机／服务／转发配置、执行命令、文件操作、传输和构建都显示在同一行。短命令返回后，顶栏显示操作结果（如「已获取转发列表」）6 秒。新操作会立即更新这一行，展开后可查看对应的 CLI 命令。该调用不计入运行数量。执行单次 SSH 命令会显示实际参数。在支持智能终端集成的交互 shell 中，顶栏可显示提示符后回显的命令，持续到远端返回提示符。OriaSSH 只能看到经过自身 CLI、终端和任务接口的操作。传输总量已知时显示百分比。同一身份并发时先显示需要你处理的请求，其余操作显示最近更新的一项。完成、取消或接管后自动切换到该身份的下一项，空闲时清除。已打开但空闲的目录或终端仍可从各自的入口管理。

### 通过 CLI 传输文件和目录

先用 `oriassh --agent Codex host list` 找到主机 ID。以下示例中的 `dev` 和 `staging` 代表返回的两个 ID。源可以是文件或目录，目标是已有目录，两端都用绝对路径。目录按原名递归复制。

```sh
oriassh --agent Codex transfer upload dev "$PWD/build" /srv/releases
oriassh --agent Codex transfer between dev /srv/releases/build staging /srv/previews
oriassh --agent Codex transfer download staging /srv/previews/build "$HOME/Downloads"
```

每条命令返回一个操作 ID。上传和下载分别使用各自的操作权限，并核对来源与目标是否在授权路径内。「项目授权目录」管理 Agent 可以开展开发工作的本机及远程路径。两端路径均在授权范围内且相应方向的权限为「允许」时，传输可自动开始。超出目录范围时，桌面逐次核对传输。主机间传输使用源端的下载权限和目标端的上传权限。授权提醒列出实际账户和两端路径。需要凭证或核对指纹时，点击桌面的常驻提醒完成认证。

打开「文件传输 → 传输列表」可查看发起者、路径和进度，暂停、继续、取消或处理重名冲突。两台远程主机之间沿用桌面的直传探测与中转。Agent 用 `operation status ID` 或 `operation wait ID` 读取同一任务的状态，用 `operation cancel ID` 取消自己的操作。`waiting_for_transfer` 表示队列已暂停或在等待用户处理冲突。平时用 `file` 或 `task` 编辑代码，传输列表只记录显式传输。

### 通过 CLI 创建与切换主题

```sh
oriassh theme template > coast.json
oriassh theme tokens color.primary
oriassh theme tokens gradient.bg
oriassh --agent Codex theme create --name "海岸" --file coast.json
oriassh --agent Codex theme use NEW_THEME_ID
oriassh --agent Codex theme edit NEW_THEME_ID --file coast.json --name "浅海"
oriassh --agent Codex theme delete NEW_THEME_ID
```

`theme template` 离线输出可直接导入的 OriaTheme JSON。编辑 `modes.light` 和 `modes.dark` 中的键，例如用 `color.primary` 设置主要按钮背景、`color.primary.fg` 设置按钮文字。`theme tokens` 列出当前合约中的全部 token，指定名称可查用途、类型、是否必填、取值限制及示例。例如颜色可用 `"#3178a0"`，`font.sans` 使用字体数组，`gradient.bg` 使用带方向和色标的渐变对象。

`theme list` 返回当前主题和可用 ID。`theme show` 的 `result.theme` 是可编辑的主题 JSON，保存后可调整浅色和深色主题标记。创建或编辑沿用桌面主题校验，创建后可从操作回执取得新 ID。用户在「设置 → Agent 访问 → 软件配置权限 → 外观」管理主题操作权限。

### 一次授权远程开发任务

在项目授权目录的主机卡上，「清除已结束记录」清理当前 Agent 在这台主机上已结束的记录。接管后仍在运行的构建或测试可在结束后清理。目录授权继续有效。

在「设置 → Agent 访问 → 选择身份 → 项目授权目录」找到目标主机，点「添加目录」。如果主机显示「尚未授权可用的 SSH 账户」，先到「SSH 操作权限 → 账户权限」为该 Agent 开放一个账户。浏览到项目文件夹后，点弹窗底部的「添加目录」。

也可以直接告诉 Agent「在开发机的 `/srv/myapp` 修复测试」。首次收到桌面提醒时，核对目录、操作、SSH 账户和连接路线。有多个可用账户时可在卡片上选择。点「本次允许」授权当前任务，或点「添加目录」保存授权并继续当前任务。

```sh
oriassh task open <host-id> /srv/myapp
oriassh task list
oriassh task read <task-id> /srv/myapp/src/main.c
oriassh task write <task-id> /srv/myapp/src/main.c --file ./main.c --version <version>
oriassh task exec <task-id> -- python3 --version
oriassh task run <task-id> build
oriassh task run <task-id> test --filter parser --verbose
oriassh task status <task-id>
oriassh task end <task-id>
```

已添加的目录与其子目录可按主机权限直接打开。`task open HOST ROOT --name 名称` 仅设置任务名称，沿用该目录的操作权限和自动工具选择。`--actions`、`--tool` 和 `--minutes` 可显式指定任务范围、工具和时长。项目会话默认不限时。需要限时时可通过 `--minutes` 指定 1 到 480 分钟。允许使用项目目录时，Agent 知道主机 ID 和目录路径即可发起一次包含当前 SSH 路线和目录的请求。隔离构建和测试随读取权限启用。若 SSH 需要凭证或首次核对指纹，从桌面提示继续。CLI 启动完成后，`ready.result.taskId` 是本次会话的操作 ID。首次请求时，选择「添加目录」可记住该 Agent 在所选主机、SSH 账户及路线上的目录授权。后续会话可以更换构建工具或时长，目录会保留直到撤销授权。选择「本次允许」仅开放当前会话。可在 `host list` 的 `projectDirectories` 查看已添加的项目目录。

授权绑定当前 SSH 账号及跳板路线。移除目录会撤销失去覆盖的活动会话，删除主机会清理对应授权。

文件操作和构建默认返回最终结果。若使用 `--no-wait`，可用 `task wait <task-id> <id>` 取得结果。读取返回 Base64 数据、版本及可选的下一页偏移量。新建文件省略 `--version`。覆盖时提交读取所得版本，遇到 `version_conflict` 时先重新读取并合并。再次覆盖仍会校验版本。「完全托管」按生效的写入权限执行，其他模式会在桌面列出路径、写入字节数和目标版本供确认。单次读取 32 KiB，每次写入最多 256 KiB。运行期间可用 `task status` 查看最近输出和已改动路径。

`task exec TASK -- PROGRAM [ARG ...]` 在会话的首个项目目录中执行程序，可使用该 SSH 账户允许的工具。诊断命令、固定命令及其他命令沿用该账户的执行规则，待批准、拒绝和操作结果与 `oriassh exec` 一致。

隔离构建需要远端系统 Python 3、项目工具链，以及可用的 Linux Bubblewrap 或 macOS sandbox-exec。构建器复制当前项目，在离线副本中执行 `make build/test`、`cargo build/test` 或 `npm run build/test`，任务缓存与其他任务隔离。默认按项目中的 Cargo.toml、package.json、Makefile 系列文件识别工具，在多工具项目中也可用 `task run … --tool make|cargo|npm` 指定。工具从系统路径及 `/opt/oriassh-toolchain/bin` 查找。项目需预备离线依赖。副本上限为 5 万个条目、512 MiB，跳过符号链接以及 .git、.ssh 等元数据目录。写入和删除要求目标父目录仅由可信账号管理。Make 和 npm 脚本可读取 `ORIA_TEST_FILTER` 与 `VERBOSE`，Cargo 测试接收筛选参数。可加 `--artifact <相对文件名>` 在成功回执中取回 256 KiB 以内的产物，再用任务写入命令保存。隔离环境不可用时仍可编辑文件，也可通过原有的 `exec` 逐次申请执行。

CLI 如需在同一会话打开多个项目或扩展已有会话，使用 `task open <host-id> --file scope.json` 和 `task extend <task-id> --file scope.json`。文件包含完整目标范围，例如 `{"name":"修复测试","roots":["/srv/myapp"],"read":true,"write":true,"build":true,"test":true,"tool":"make","minutes":90}`。桌面展示新增目录、动作和延长的时间。扩权沿用原任务 ID。

顶栏右侧的「Agent 活动」在有待办时优先显示等待确认的操作。删除项目文件需另开「删除项目文件」能力。`task delete <task-id> <绝对路径>...` 一次提交同一目录范围内的一批文件或目录，常驻危险提醒可打开完整清单。批准前后目标发生变化时重新核对。关闭提醒后仍可在顶栏处理。

在顶栏「Agent 活动」中可以直接接管或停止正在执行的目录任务。已打开但暂时空闲的任务，可以在「项目授权目录 → 运行记录」展开后接管或停止。停止只结束这次任务，已保存的目录授权仍可使用；要收回目录权限，在「项目授权目录」移除相应路径。「接管任务」保留正在运行的构建、日志和已打开的关联终端。用 `task terminal <task-id>` 打开的终端沿用独立的交互授权。接管后用户可继续在终端输入。在「设置 → Agent 访问 → 选择身份 → 项目授权目录」展开对应主机的运行记录，可查看文件改动、失败原因和构建输出。应用退出后任务授权失效。

### 通过 CLI 运行转发与服务

在「设置 → Agent 访问」可按需调整本地、远端、动态转发与服务动作。默认预设下，在已开放的 SSH 路线上可直接启动已配置的本机回环转发。需审批时，桌面会显示账号、跳板路线、监听端点或服务动作。反向转发和非回环监听只能选择「本次允许」。端点、路线、账号或服务版本改变后按新范围核对。

```sh
oriassh --profile dev forward list --json
oriassh --profile dev forward start <rule-id> --json
oriassh --profile dev forward status <rule-id> --json
oriassh --profile dev forward open <rule-id> --json
oriassh --profile dev forward stop <rule-id> --json

oriassh --profile dev service list --json
oriassh --profile dev service run <service-id> --host <host-id> --action <action-id> --json
```

服务动作取自桌面已启用执行的服务。`service list` 返回动作 ID 和可用检查。配置了探针时可用 `--action '$status'` 或 `--action '$health'`。在「完全托管」范围内，CLI 按生效的服务动作权限执行。需要逐次确认的动作应在账户权限中设为「询问」。其他模式仍核对服务命令的执行前确认设置。Agent 新增动作或修改已有动作的执行内容时，配置草稿须符合当前软件配置权限。仅修改动作显示名称可沿用原策略。打开已配置的网页、VNC 或代理浏览器沿用相应的打开权限。服务动作结果包含退出码、是否已提交远端及状态与健康观测。`forward status RULE_ID` 返回运行阶段和实际监听地址、端口。使用动态端口时应等监听就绪后读取。`forward stop` 在自己启动的监听结束后返回 `completed`，退出码为 0。若撤销的是尚未创建监听的请求，结果包含 `cancelledPending: true`，原启动操作返回 `cancelled`。

| CLI 状态 | Agent 的下一步 |
| --- | --- |
| `starting`、`connecting`、`running` | 保持当前命令运行。使用 `--no-wait` 时可用操作 ID 调用 `operation wait`。 |
| `waiting_for_approval` | 请用户在 OriaSSH 核对并批准该动作。 |
| `waiting_for_auth` | 提示用户：“请点击 OriaSSH 中的「去认证」，在弹窗输入凭证。” |
| `waiting_for_trust` | 提示用户点击 OriaSSH 的指纹提醒，通过可信渠道核对 SHA256 指纹。 |
| `completed` | 读取 `result`。 |
| `unknown` 或 `result.remoteOutcome` 为 `unknown` | 操作可能已在远端生效；先核对实际服务状态。 |
| `result.submitted` 为 `true` 且 `result.outcome` 为 `unknown` | 本机操作可能已经开始或送达终端，重试前先核对实际结果。 |

桌面优先使用该账号的已存凭证。认证与首次指纹核对都先发常驻提醒，用户点击后才显示弹窗。划走提醒后可从顶栏待办继续。提交后原操作自动继续，Agent 使用同一个 ID 查询结果。等待输入的请求可以取消，五分钟超时后需重新发起。凭证只在 OriaSSH 内输入。取消正在执行的服务动作时，已发生的远端影响可能保留。


### 通过 CLI 配置和运维已有资源

以下命令使用同一 Agent 身份。运行命令返回等待状态时，在桌面核对通知后继续同一个操作。

```sh
oriassh --agent Codex host test HOST_ID --login LOGIN_ID
oriassh --agent Codex service connect SERVICE_ID --via FORWARD_ID
oriassh --agent Codex service run SERVICE_ID --host HOST_ID --action ACTION_ID
oriassh --agent Codex service open SERVICE_ID --host HOST_ID
oriassh --agent Codex file mkdir HOST_ID /approved/new-folder
oriassh --agent Codex file rename HOST_ID /approved/old.txt new.txt
oriassh --agent Codex transfer pause OPERATION_ID
oriassh --agent Codex transfer resume OPERATION_ID
oriassh --agent Codex terminal close SESSION_ID
```

`host test` 只完成 SSH 连接和登录核对，省略 `--login` 时使用 Agent 默认账户，未设默认时使用唯一可用的目标账户。已有手动主机可在草稿中设置 `host.address`、`host.user`、`host.port` 和 `host.proxyJump`。跳板用逗号分隔的已保存主机 ID 按顺序配置，`null` 清除链路。新连接用新配置，原有转发在状态里提示配置已变更。

服务草稿的 `service.loginId` 选择该主机已关联的身份，`null` 跟随主机默认身份。`service.port` 与已关联的 L 目标端口和 R 监听端口一并保存。需要自定义检查时，用 `service.control` 提交完整的控制配置，字段包含 `statusProbe`、`healthProbe`、`startActionId`、`checkAfterActions` 和 `ttlSecs`。状态探针可引用非交互的状态动作，健康探针可配置命令、退出码和可重复等待策略。组合启动使用已保存、已启用的服务配置，按既有状态、启动、健康与连接流程执行。查看示例可运行 `oriassh help config`。

转发草稿支持 `forward.autoConnect` 和 `forward.reconnect`，其中重连策略包含 `enabled`、`maxAttempts`、`initialDelaySecs` 和 `maxDelaySecs`。`forward status` 返回失败类型、状态消息、重试次数与时间、目标健康状态及配置变更标记。D 代理打开关联网页时使用服务的 HTTP 或 HTTPS 协议。

远程新建目录与重命名沿用授权写入目录。重命名在同一父目录内完成。传输控制只接受当前 Agent 的有效操作 ID。暂停请求提交后，原操作的进度会在传输停止时更新为 `paused`。关闭共享终端前桌面展示分栏，确认后关闭原会话。

### 让 Agent 分析当前终端标签

你可以自己执行命令，再让 Agent 分析结果。默认读取活动标签；传入 `--session` 可定位任意已列出的分栏，包括其他标签里的分栏。

```sh
oriassh terminal history
oriassh terminal sessions
oriassh terminal history --session SESSION_ID --list --query "git status" --limit 10
oriassh terminal history --session SESSION_ID --record BLOCK_ID
oriassh terminal history --session SESSION_ID --after CURSOR
```

`--list` 返回匹配的命令、工作目录和记录 ID（`block`）。用 `--record` 读取指定记录及输出。有下一页时，将该分栏的 `next` 传给 `--after`。每个会话在内存中最多保留 500 条、约 2 MB，长输出会标记 `truncated`。清屏会清除该分栏的记录。依赖活动标签的请求在切换标签后失效，按面板 ID 发起的请求仍指向原面板。

SSH 分栏使用对应主机的「读取终端内容」权限。本机分栏的命令记录由分栏右键菜单单独共享和收回。

| 权限 | 控制的操作 |
| --- | --- |
| 执行查询命令 | 执行下文列出的系统和账户查询。 |
| 执行普通命令 | 运行已启用的服务动作，例如 `exec HOST --service SERVICE_ID --action start`。 |
| 执行高风险命令 | 通过 `exec` 运行自定义命令，审批展示实际参数。设为「允许」时需要二次确认。 |
| 读取终端内容 | 读取指定分栏的实时输出和命令记录。 |
| 向终端发送命令 | 加入或打开共享终端，将命令预填到该分栏的命令输入区。 |
| 可执行终端命令 | 提交待执行命令，或向当前远端程序发送按键。设为「允许」时需要二次确认。 |

这两项高风险权限设为「每次询问」时，可以在通知或 Agent 待办中核对命令和目标，再点击一次「本次允许」。

### 通过 CLI 读取远程文件和执行单次命令

根据服务器系统给主机命名时，可先执行 `oriassh --agent Codex exec HOST_ID -- uname -s` 查询类 Unix 系统的内核名称。Linux 发行版名称通常可从服务器的 `/etc/os-release` 中读取。当前预设允许申请单次命令、且首次使用已保存的主机时，桌面先核对该主机的 SSH 账号及跳板路线，随后按「查询」的设置执行。CLI 会在同一会话等待所需审批。已禁止的主机或命令继续受原策略约束。得到结果后用 `config preview` 预览主机名称变更，再用 `config apply` 提交。

在「设置 → Agent 访问 → SSH主机权限」选择主机并设置权限。也可在主机编辑器修改同一份授权。

- **读取文件**。在「项目授权目录」为该主机选择远程文件夹，例如 `/srv/reports`。主机模式可选「允许」或「每次询问」。仅已授权目录及其子路径可以列举或读取，路径各级的符号链接会被拒绝。两种模式都需要先添加目录。SSH 路线或身份变化后需重新授权。
- **查询**。选择「询问」时，桌面展示主机、账户、完整命令和参数。在已授权账户及路线下，内置诊断包括 `uname`（可带 `-s`、`-r`、`-m` 或 `-a`）、`id`（可带 `-u` 或 `-un`）、`whoami` 和 `cat /etc/os-release`。其他命令按固定命令或任意命令策略判定。命令使用 SSH 账号自身的权限，可能访问读取目录以外的文件。输出和文件内容只在请求方的临时操作结果中提供。

```sh
oriassh --profile dev file list <host-id> /srv/reports
oriassh --profile dev file read <host-id> /srv/reports/build.log
oriassh --profile dev exec <host-id> -- uname -s
```

文件列表每页最多 64 项。读取每块最多 32 KiB，JSON 的 `data` 为 Base64。`operation status <id> --raw` 和 `operation wait <id> --raw` 将已完成的文件块原样写到 stdout；若需先处理认证，按提示完成后可用同一 ID 再取。后续页或块使用 `file list` 或 `file read` 的 `--offset <nextOffset>`，直至 `nextOffset` 为空。每次读取重新打开路径，读取期间改动文件或目录可能改变后续块或页。

命令在 `--` 后按程序和参数传入，参数中的空格及 `--json` 等字面值会保留。已执行的命令直接返回 `stdout`、`stderr`、远端退出码及信号，输出不受终端读取权限影响。每个输出流最多返回 24 KiB，附编码和截断标记。超时或断线后远端结果未能确认时会返回 `unknown`。操作 ID 可重复查询，重新发起 `exec` 按当前权限重新判断是否需要审批。

这两项能力面向使用 POSIX 登录 shell 的远端。限定目录读取通过 SSH 启动随应用提供的只读 SFTP 处理器，要求远端为 Linux（可读取 `/proc/self/fd`）或 macOS，并提供 `/usr/bin/python3`。无需在主机安装 OriaSSH。仅开放标准 SFTP 子系统的账号无法启动此处理器。凭证及首次指纹仍由常驻 toast 提醒，点击才打开弹窗。

### 通过 CLI 写入远程文件

在「设置 → Agent 访问」或主机编辑器中，为对应 Agent 开启「写入远程文件」，在「项目授权目录」选择文件夹。「允许」可直接新建。在「仅高风险询问」和「完全托管」下，也可在目录内直接按版本覆盖。「每次询问」逐次提醒。更换 SSH 账号或跳板路线后须重新授权。

```sh
oriassh --profile dev file write <host-id> /srv/reports/result.bin --file ./result.bin
```

用 `--file -` 从标准输入接收原始字节。每次提交完整文件，最多 256 KiB，支持空文件和二进制内容。远程父目录必须已经存在。成功结果包含字节数、SHA-256 和是否覆盖。遇到凭证或首次指纹待办时，按 CLI 提示点击 OriaSSH 的常驻 toast，完成后继续查询同一操作 ID。

同名文件会返回 `file_exists` 和当前 `version`。如确实需要覆盖，把版本传给新的写入请求。需要审批时，桌面会展示主机、账号、路径、字节数和新内容的 SHA-256。

```sh
oriassh --profile dev file write <host-id> /srv/reports/result.bin --file ./result.bin --overwrite <version>
```

若写入前文件被替换、修改或删除，结果为 `version_conflict`。先用不带 `--overwrite` 的写入请求取得 `file_exists` 回执中的版本，再读取、合并并携带该版本提交。如果目标已经不存在，这条不带 `--overwrite` 的请求会新建文件。当前应用会话内，对同一目标的下一次独立覆盖会再次校验版本。「完全托管」按生效的写入权限执行，其他模式还须通过桌面一次性确认。并发新建同名文件最多一个成功。若另一方恰在提交时创建文件，返回的 `file_exists` 可能没有版本，可再次按新建方式提交，获取当前版本。覆盖会锁定并核对原文件句柄，保留其权限。远端其他程序仍应避免同时写同一文件。若覆盖已提交后断线或磁盘出错，结果可能为 `unknown`，文件也可能已部分写入，应核对远端状态再决定是否重试。

写入沿用上述 Linux / macOS 与系统 Python 3 要求。目标仅限普通文件，路径各级不得使用符号链接，覆盖拒绝多硬链接及带 setuid/setgid 位的文件。目录链须由 SSH 用户或 root 拥有。直接父目录不得对组或其他用户开放写权限；更上层允许使用带粘滞位的公共目录（如 Linux 的 /tmp）。新建文件以私有权限发布。

### 通过 CLI 使用共享终端

用 `terminal sessions` 查看有权发现的标签、分栏、主机、SSH 账户 ID 和 `sessionId`。指定 `sessionId` 加入已经打开的 SSH 分栏，也可在桌面分栏的右键菜单将会话交给 Agent。用 `terminal open HOST_ID` 打开 SSH 终端，可加 `--login LOGIN_ID` 指定账户。该命令只会复用同一账户、同一路线下已交给此 Agent 的分栏。命令获准并完成认证后，`ready` 回执返回分栏的 `sessionId`。

```sh
oriassh terminal sessions
oriassh terminal attach SESSION_ID
oriassh terminal read SESSION_ID
printf '%s\n' 'pwd' | oriassh terminal send SESSION_ID --stdin
oriassh terminal execute SESSION_ID
oriassh terminal status SESSION_ID
```

`send --stdin` 将命令预填到指定分栏的命令输入区。你可以直接编辑，按 Enter 执行当前输入，按 Esc 清除草稿。Agent 用 `terminal execute` 提交自己发送的草稿，需要「可执行终端命令」。也可用 `send --execute --stdin` 发送并执行一条新命令，同时检查发送与执行权限。`terminal key` 单独提交按键，需要执行权限。

`read` 返回 Base64 字节及游标 `next`，下一页使用 `--after NEXT`。一页最多 32 KiB，会话最多保留 256 KiB 和 512 帧。回放窗口溢出或跳过人工输入时段的输出时，`gap` 为真。

需要你回应密码、菜单或其他提示时，Agent 用 `terminal request-input SESSION_ID` 将输入权交还给你。客户端在原分栏等待。Enter 提交，单键菜单可用 `--finish key`。Agent 可用 `terminal status` 检查输入权。在终端直接输入私密信息。标准 SSH 或 sudo 密码提示也可自动触发交接。提交后输入权自动归还 Agent。出现输入请求时，可选择取消本轮请求。

SSH 地址右侧的停止按钮显示当前 Agent 名称。点击后撤销本轮分栏读取、输入和未提交的命令，保留原 SSH 连接、滚动历史和远端程序。Agent 需要继续时再发起 `terminal attach`，应用按当时的权限决定是否弹出审批。

## 选择 L、R 还是 D

| 方式                       | 使用目的                 | 监听在哪里 | 谁连接目标 | 客户端如何使用               |
| -------------------------- | ------------------------ | ---------- | ---------- | ---------------------------- |
| **L · 访问远端服务**       | 本机访问一个固定远端服务 | 此电脑     | SSH 服务端 | 访问本机监听端口             |
| **R · 让远端访问本地服务** | 远端访问一个固定本机服务 | SSH 服务端 | 此电脑     | 在远端访问监听端口           |
| **D · 动态 SOCKS5 代理**   | 借 SSH 主机访问多个目标  | 此电脑     | SSH 服务端 | 将软件配置为使用 SOCKS5 代理 |

- 访问一个数据库、网页后台或 VNC 服务：通常选择 **L**。
- 让服务器访问你电脑上的开发服务：选择 **R**。
- 用浏览器访问多个内网站点或服务器上的多个端口：可以选择 **D**。

**`127.0.0.1` / `localhost` 指哪台电脑，取决于谁连接目标。** L 的目标回环地址指 SSH 服务端；R 的目标回环地址指此电脑；D 请求中的目标回环地址在请求确实经过代理时指 SSH 服务端。D 的浏览器绕过代理问题见后文。

## 添加和管理 SSH 主机

### 从本机 SSH 配置添加

1. 点击「添加主机」，查看自动发现的候选主机，也可以搜索名称或地址。
2. 选择需要的主机并添加。
3. 查看主机详情中的地址、端口、用户名、认证方式及配置诊断。

应用读取本机 SSH 客户端配置并跟随 `Include`，包括用户的 `~/.ssh/config`（Windows 下为 `%USERPROFILE%/.ssh/config`）。在「设置 → 连接 → 本机 SSH 配置」可添加额外的 SSH 配置文件，并控制「自动检测配置变化」。也可以手动刷新。

发现和同步仅解析配置，不执行配置命令、不登录主机，也不会自动运行配置中的 `LocalForward`、`RemoteForward` 或 `DynamicForward`。**添加主机后，还需要在 OriaSSH 中创建转发规则。**

来源主机的连接字段由 SSH 配置文件管理，在应用内只读。要修改地址或用户名，可以编辑源文件并刷新，或使用「创建可编辑副本」另存为手动主机。显示名称与标签可以在应用内单独设置。

### 手动添加

1. 在「添加主机」中转入手动添加。
2. 填写名称、SSH 主机地址和端口。点击名称旁的头像设置图标和颜色。
3. 选择当前 SSH 凭证。可从主机编辑器管理凭证，也可在「设置 → SSH 凭证」直接查看和编辑用户名、可选别名、认证方式及候选私钥路径。同一条凭证可以用于多台主机。
4. 按需设置标签、跳板主机、超时及保活参数。
5. 保存；需要验证时选择「保存并测试」，或保存后在主机详情点击「测试连接」。

在主机编辑器的「SSH 凭证」中可以关联多个账号。主机关联多条凭证时，可用卡片顶部的钥匙按钮直接切换当前凭证。终端启动页和文件传输主机列表会显示当前用户名，新建连接使用该凭证。已连接的终端和文件面板继续使用原账号。要切换文件面板中的账号，可断开后重新连接，或从主机卡重新打开文件传输。所有转发启动时使用主机当前凭证。切换凭证后，运行中的转发继续使用原账号，下次启动使用切换后的账号。有主机关联的凭证需要先解除关联才能删除。给凭证填写别名后，选项会显示「别名 · 用户名」。

认证方式为「密码」或「自动」时，可填写可复用凭证的密码。密码只存于本机系统凭据库，连接时自动使用。新凭证留空会在需要密码时询问。已保存的密码被拒绝后，输入的新密码经 SSH 密码认证成功后会替换旧值。编辑凭证时可留空沿用已存密码，也可明确清除。

例如，连接命令为 `ssh -p 1020 devuser@ssh.example.com` 时，对应字段为：

| 字段         | 填写内容          |
| ------------ | ----------------- |
| 名称         | 我的服务器        |
| SSH 主机地址 | `ssh.example.com` |
| SSH 端口     | `1020`            |
| 凭证用户名   | `devuser`         |

系统代理指 **SSH Agent 认证代理**，用于使用已加载的密钥完成 SSH 认证，与 D 的 SOCKS5 网络代理不同。

### 测试连接、认证与指纹

「测试连接」只验证 SSH 连接、认证和服务器身份，不创建转发、不执行远程命令，也不代表某个业务服务已经可用。

首次连接时，根据管理员或可信渠道提供的信息核对主机密钥指纹；使用跳板时，每一跳都要分别核对。已信任的指纹发生变化时，应用拒绝连接，应先确认服务器是否重装或更换了主机密钥。

密码或加密私钥的口令在认证弹窗输入。Windows/macOS 可主动勾选「记住密码」，仅在实际密码认证成功后写入当前用户的系统凭据库；私钥口令不保存。已有保存密码时可留空复用，也可点击「清除已保存密码」。取消勾选不会删除已经保存的密码。

### 跳板与主机维护

目标主机不能直连、需要经过堡垒机时，先添加跳板主机，再在目标主机的 ProxyJump 路线中按顺序选择。每一跳使用自己的认证与指纹校验，转发目标仍由最终 SSH 服务端访问。

从顶栏搜索定位主机，点击主机卡片的「… → 删除」，或选中一张 SSH 主机卡片后按 Backspace 或 Delete。确认框会列出随这台主机删除的服务和转发。被其他已添加主机用作跳板的主机，需要先修改相关路线，进行中的主机测试也需先停止。若该主机或跳板有活动终端、传输或远程任务，可取消删除，或选择「停止服务并删除」。顶栏的撤销按钮和空白处右键菜单可恢复主机、转发和服务关联。删除配置来源主机只移除应用内记录，SSH 配置文件仍由系统管理。

需要添加相似主机时，可从 SSH 配置主机卡片的「…」菜单选择「创建副本」。副本保留可编辑的连接设置，凭证从凭证库重新选择。可以添加多条凭证并设定默认项，保存后创建为独立的主机。

## 创建和管理转发

- **L 转发**：在「此电脑」和主机上有端口的服务之间双向拖线，松手后直接保存一条未启动的转发。新转发沿用服务颜色和端口。点击服务卡上的 L 类型标签可打开转发操作并编辑配置。
- **R / D 转发**：点击 SSH 主机卡片顶部的「新建转发」按钮，选择「R · 远程转发」或「D · SOCKS5 代理」，再填写名称和端口。字段中的地址只填主机名或 IP。点击「保存」会保存规则，点击「保存并启动」会继续认证并建立转发。

L/R 可以设置 HTTP、HTTPS 或 VNC 服务协议。等待转发显示「监听中」后，再用对应客户端访问。

服务协议用于「打开服务」快捷入口，**不会修改服务端口、安装服务、把 HTTP 转成 HTTPS，或改变转发的数据内容**。VNC 可使用[内置远程桌面](#vnc-远程桌面)或系统默认客户端。noVNC 等网页入口应按实际服务选择 HTTP/HTTPS。

连接图中的「打开服务」按钮位于 HTTP、HTTPS 或 VNC 协议旁。D 的代理浏览器按钮位于 SOCKS5 旁。规则就绪且入口可用时，可用该按钮打开对应程序。R 的远端回环监听无法从此电脑直接打开；D 则需要自行配置客户端代理。

### 日常操作

- **详情**：查看实际状态、监听路径、认证方式、流量、活动连接及重试信息。
- **编辑**：修改运行中的连接参数时，可保存供下次启动使用，或保存并重新连接。重新连接会中断这条转发上的现有连接。仅修改名称、颜色或服务协议时直接保存即可。
- **从此转发新建**：以已有规则为起点创建另一条规则，保存前检查监听端口是否冲突。
- **停止**：关闭监听、断开该规则已有业务连接，并取消重试。
- **删除与撤销**：删除会停止对应连接；在顶栏或画布空白处右键菜单可分别撤销本次应用运行内最近 20 次删除。撤销主机删除会同时恢复随它删除的转发。单独删除的转发依赖已删除的主机时，请先恢复主机。恢复的主机和规则保持停止，自动连接关闭。

批量启动按主机收集认证信息，各规则独立建立连接；结果中的「已受理」表示请求已提交，是否成功仍以各规则实际状态为准。

松手未落在有效目标时会取消连线。需要更换 R/D 转发关联的主机时，将转发条目的边缘拖到另一台主机卡片，在编辑器中保存。键盘操作时，Tab 聚焦卡片或条目边缘，Enter 开始，以方向键切换目标，Enter 确认或 Esc 取消。

L 和 D 的本机端口默认由系统在启动时分配。监听成功后，在任一端的浮卡中可查看本次监听地址。需要稳定地址时，点击本机端口数字，在编辑器输入端口，输入后会取消「自动」。拖动节点或本机连接点可整理布局，双击本机连接点可恢复自动排列。主机端的自动连接点位于对应服务或转发地址行的左侧或右侧，随两张卡片的相对位置选边。手动设置的主机端点位置优先。

## 场景一：访问服务器上的网页或数据库（L）

假设 SSH 主机上的网页后台只监听 `127.0.0.1:3000`，希望从此电脑的浏览器访问。先在该主机上添加端口为 `3000` 的网页服务，连接服务与「此电脑」以创建 L 转发。

| 转发字段                      | 填写内容                      |
| ----------------------------- | ----------------------------- |
| 转发方式                      | L · 访问远端服务              |
| SSH 主机                      | 已添加的服务器                |
| 本机监听地址                  | `127.0.0.1`                   |
| 本机监听端口                  | `13000`                       |
| 目标地址（由 SSH 服务端访问） | `127.0.0.1`                   |
| 目标端口                      | `3000`                        |
| 服务协议                      | HTTP（假设服务本身使用 HTTP） |

保存并启动后，在此电脑打开：

```text
http://127.0.0.1:13000
```

```text
此电脑浏览器 → 本机 :13000 → SSH 隧道 → 服务器 127.0.0.1:3000
```

浏览器无需设置代理。服务器不需要把 `3000` 暴露到公网，只需 SSH 服务端能够访问该端口且允许转发。

同样的方法也适用于以下服务，每个固定目标创建一条 L 规则：

| 服务       | 本机监听示例      | 目标示例（由 SSH 服务端访问） | 客户端连接方式                                   |
| ---------- | ----------------- | ----------------------------- | ------------------------------------------------ |
| PostgreSQL | `127.0.0.1:15432` | `127.0.0.1:5432`              | 数据库客户端连接 `127.0.0.1:15432`，不选服务协议 |
| 内网网页   | `127.0.0.1:18080` | `10.20.0.15:8080`             | 浏览器打开 `http://127.0.0.1:18080`              |
| VNC        | `127.0.0.1:15900` | `127.0.0.1:5900`              | VNC 客户端指定主机 `127.0.0.1`、端口 `15900`     |

数据库或 VNC 自身的登录认证仍由对应客户端处理。如果网页会重定向到内部域名，或依赖特定域名的证书与 Cookie，还需处理应用自己的地址配置；仅转发端口不会改写网页或证书。

## 场景二：让服务器访问本机开发服务（R）

假设此电脑已运行 `127.0.0.1:3000` 的 HTTP 开发服务，希望 SSH 服务器上的程序访问它。

| 转发字段                 | 填写内容               |
| ------------------------ | ---------------------- |
| 转发方式                 | R · 让远端访问本地服务 |
| SSH 主机                 | 已添加的服务器         |
| SSH 服务端监听地址       | `127.0.0.1`            |
| SSH 服务端监听端口       | `18080`                |
| 目标地址（由此电脑访问） | `127.0.0.1`            |
| 目标端口                 | `3000`                 |

启动后，**在 SSH 服务器上**访问：

```text
http://127.0.0.1:18080
```

```text
服务器程序 → 服务器 :18080 → SSH 隧道 → 此电脑 127.0.0.1:3000
```

如果希望其他电脑也能通过服务器访问，远端监听需要使用允许外部访问的地址，同时满足 SSH 服务端的 `GatewayPorts`、`AllowTcpForwarding`、`PermitListen` 等策略、网络映射及防火墙要求。**R 显示「监听中」不等于已经获得公网入口**；共享 IP 或 NAT 环境仍可能需要管理员额外映射端口。

## 场景三：通过 SSH 代理访问多个服务（D）

D 在此电脑提供一个 SOCKS5 代理入口，由使用代理的软件在每次请求时指定目标地址和端口。

### 建立代理

| 转发字段     | 填写内容               |
| ------------ | ---------------------- |
| 转发方式     | D · 动态 SOCKS5 代理   |
| SSH 主机     | 能访问目标服务的服务器 |
| 本机监听地址 | `127.0.0.1`            |
| 本机监听端口 | `1080`                 |

D 不填写固定目标。保存并启动，等待「监听中」。

### 配置浏览器或其他客户端

在支持 SOCKS5 的浏览器代理设置或代理工具中填写：

```text
代理类型：SOCKS5
代理地址：127.0.0.1
代理端口：1080
代理认证：无
```

使用内网域名时，启用客户端的“通过 SOCKS5 代理解析 DNS”或等效选项，使客户端把域名交给代理。SSH 登录密码只在 OriaSSH 认证时输入，不填入 SOCKS 代理的用户名或密码。

应用不会自动修改浏览器或系统代理。客户端必须实际使用该代理，且目标不能命中其直连或绕过规则。不同客户端的设置入口与能力不同，请以客户端文档为准。

Windows/macOS 也可在 D 转发「监听中」时，点击连接图中该转发的「打开代理浏览器」地球图标，选择带彩色图标的 Microsoft Edge、Google Chrome 或 Mozilla Firefox（需预先安装在默认位置）。应用直接打开专用数据目录的独立空白窗口，不显示终端或控制台；自动配置该 D 的 SOCKS5 地址并允许回环目标经过代理。在新窗口中输入服务器服务地址，例如 `http://127.0.0.1:3000`。已关联服务时，也可点击 D 转发上关联的服务图标，再选择浏览器，按服务配置的 HTTP 或 HTTPS 协议及端口直接打开网页。日常浏览器窗口及系统代理不会随之修改。

专用窗口的缓存和网站数据保存在应用数据目录的 `proxy-browsers/`，与日常浏览器分离；不同浏览器、规则和运行代次不共用数据目录。Edge/Chrome 在同一运行代次重复打开会复用该专用浏览器实例；Firefox 每次打开使用新的独立配置目录和实例，避免已有实例锁定配置，专用配置已启用 SOCKS5 远端 DNS 和回环目标代理。转发停止后窗口不会自动关闭，但该代理将不可用；启动新的运行代次后请通过按钮打开对应的新窗口。此入口不自动启动转发或服务器服务。不支持 Safari；应用不读写系统代理设置。

### 访问不同目标

假设 SSH 服务端能够访问以下内网服务，浏览器使用代理后可直接访问：

| 服务     | 浏览器地址               |
| -------- | ------------------------ |
| 网页后台 | `http://10.20.0.15:3000` |
| 文件服务 | `http://10.20.0.15:8080` |
| 监控面板 | `http://10.20.0.16:9000` |

```text
浏览器 → 此电脑 SOCKS5 :1080 → SSH 隧道 → SSH 服务端 → 本次请求的目标
```

`1080` 是代理入口，`3000`、`8080`、`9000` 才是服务端口。浏览器地址栏不填写 `http://127.0.0.1:1080`，因为 SOCKS5 入口本身不是网页服务。

### 服务只监听服务器的回环地址怎么办？

如果服务只监听 SSH 服务端的 `127.0.0.1:3000`，SOCKS5 目标应为 `127.0.0.1:3000`，浏览器地址为 `http://127.0.0.1:3000`。**只有该请求确实经过代理时，才会连接服务器的回环地址。**

浏览器可能默认让 `localhost`、`127.0.0.1`、`::1` 绕过代理，结果连接的是此电脑。仅清空可见的“代理例外”列表，也未必能取消浏览器的隐式绕过。Chromium 的相关规则见其 [官方代理说明](https://chromium.googlesource.com/chromium/src/+/HEAD/net/docs/proxy.md#implicit-bypass-rules)。

处理方式：

1. 如果服务也监听服务器的网卡地址，使用 SSH 服务端实际能访问的该地址，并确认客户端没有绕过它。
2. 如果客户端支持让回环目标经过 SOCKS5，按客户端说明配置；这会改变该客户端访问本机地址的行为，使用结束后恢复原代理配置。
3. 如果只需访问几个固定端口，改用 L 转发，浏览器无需配置代理。

### 用 curl 单独确认代理路径

在此电脑的终端执行以下命令，需要已安装 curl，并已启动本节的 D 转发与服务器上的 HTTP 服务：

```sh
curl --max-time 15 --noproxy "" --socks5-hostname 127.0.0.1:1080 http://127.0.0.1:3000/
```

Windows PowerShell 中使用原生程序名 `curl.exe`，避免同名别名；旧版 PowerShell 对空字符串参数的传递可能不同，可在命令提示符（cmd）中运行同样的 `curl.exe` 命令。

`--socks5-hostname` 指定 SOCKS5 代理并将目标域名交给代理，`--noproxy ""` 清空本次命令的代理绕过列表，`--max-time 15` 限制等待时间。参数定义见 [curl 官方手册](https://curl.se/docs/manpage.html#--socks5-hostname)及 [noproxy 说明](https://curl.se/docs/manpage.html#--noproxy)。

预期收到服务器上该 HTTP 服务的响应；如果 curl 可用而浏览器不可用，优先检查浏览器的代理类型、端口和绕过规则。

## 场景四：共享 IP，只分配一个 SSH 端口

假设平台给你分配了 `10.0.0.8:1020`，这是一条映射到你所用服务器 SSH 服务的入口。`10.0.0.8` 在此仅为示例私网地址，不表示公网 IP；关键是此电脑可以到达它，并能通过 `1020` 建立 SSH 连接。

服务器上的多个 HTTP 服务分别监听 `127.0.0.1:3000`、`:8080`、`:9000`，没有额外对外端口。

### 主机填写方式

| 主机字段     | 填写内容              |
| ------------ | --------------------- |
| SSH 主机地址 | `10.0.0.8`            |
| SSH 端口     | `1020`                |
| 用户名       | 平台分配的 SSH 用户名 |

### 方案 A：为固定服务分别创建 L 转发

三条规则均选择上述 SSH 主机：

| 本机监听          | 目标地址（由 SSH 服务端访问） | 目标端口 | 此电脑浏览器访问         |
| ----------------- | ----------------------------- | -------- | ------------------------ |
| `127.0.0.1:13000` | `127.0.0.1`                   | `3000`   | `http://127.0.0.1:13000` |
| `127.0.0.1:18080` | `127.0.0.1`                   | `8080`   | `http://127.0.0.1:18080` |
| `127.0.0.1:19000` | `127.0.0.1`                   | `9000`   | `http://127.0.0.1:19000` |

不需要浏览器代理，也不需要平台额外开放三个服务端口。每条规则独立连接同一个 SSH 入口。

### 方案 B：一条 D 转发承载多个服务请求

选择上述 SSH 主机，建立本机 `127.0.0.1:1080` 的 D 转发，再按上一节配置浏览器 SOCKS5 代理与回环目标代理行为。之后分别访问服务器的三个服务：

```text
http://127.0.0.1:3000
http://127.0.0.1:8080
http://127.0.0.1:9000
```

```text
浏览器 → 本机 SOCKS5 :1080 → SSH 入口 10.0.0.8:1020
                              ├─ 服务器 127.0.0.1:3000
                              ├─ 服务器 127.0.0.1:8080
                              └─ 服务器 127.0.0.1:9000
```

所有这些请求都可通过 `1020` 建立的 SSH 隧道传输。不要把共享入口的 `10.0.0.8:3000` 当作该服务器的服务地址；共享入口不一定有这些端口映射。

如果 `1020` 实际只提供 HTTP、RDP 或其他非 SSH 服务，就不能用它建立 SSH 转发。如果 SSH 登录落在容器中，目标 `127.0.0.1` 指该 SSH 服务所在的网络环境；其他容器或宿主机上的服务需使用从那里可访问的地址。

## 预设远程命令

把服务器上的常用操作保存为按钮，之后无需记住每条命令。每项服务在所属主机卡中创建和维护。从主机卡或关联转发的服务菜单可以运行命令。确认窗口显示执行的主机和 SSH 用户。

### 创建并关联服务

1. 在画布上找到目标 SSH 主机，点击卡内的「添加服务」。填写名称，按需选择分类、颜色和图标。
2. 点击「模板导入」选择接近实际用途的模板，或自行添加启动、停止、重启、状态、日志及自定义动作。模板的使用方法见[导入服务模板](#导入服务模板)。
3. 检查每个动作的程序、路径、参数、端口和运行权限，再保存。服务程序应已安装在远端；模板中的示例内容需要按实际部署修改。
4. 需要 L 转发时，在该服务与「此电脑」之间拖线。需要通过 SOCKS5 访问时，在 D 转发的「关联服务」中选择当前主机的服务。
5. 在连接图上打开对应服务的操作菜单，选择动作，按提示核对和认证。输出会显示在 SSH 终端面板中。

在主机卡内保存服务后，即可从该卡运行命令。使用「启动并连接」时需选择具体转发。服务跟随主机当前的 SSH 凭证，确认窗口可临时切换本次执行账号。在服务编辑器的「高级 → 执行设置」中可以为服务指定固定身份，或恢复跟随主机当前凭证。

在动作的脚本或结构化参数值旁点击「插入服务端口」，然后填写服务端口。例如，服务端口为 `8888` 时，`jupyter lab --port={{service.port}}` 预览为 `jupyter lab --port=8888`。本机监听端口可以独立使用自动分配。已保存的旧命令保留原文，显式插入后才启用替换。预览期间若配置更改，请核对更新后的命令再执行。

从转发的服务菜单打开「详情」，可以运行已配置的检查或使用「启动并连接」。执行结果在终端工作区查看。

### 导入服务模板

在添加或编辑服务时点击「模板导入」，按名称或分类搜索，选中后导入草稿。模板会填入名称、颜色、图标、命令和检查设置；确认内容后再保存。取消模板选择保留原草稿。

内置模板覆盖 JupyterLab、VNC、nginx、Tomcat、Gitea、Docker、Ollama、vLLM 等开发及模型服务，以及 PostgreSQL、MySQL、Redis、Grafana、MinIO 等数据库和基础设施。普通名称的模板使用对应软件的直接命令；带「· systemd」后缀的模板和两种通用 systemd 模板位于「systemd 托管」分组。

| 模板类型 | 适合的远端环境 | 使用前确认 |
| --- | --- | --- |
| 直接命令 | 已安装对应软件，直接通过其 CLI 运行 | 可执行文件路径、配置文件、端口、模型或数据目录 |
| 专用终端中的前台命令 | 程序需要持续在前台运行或需要交互 | 执行方式为「终端界面」，按需使用不限时运行 |
| systemd 托管 | 远端已经使用 systemd 管理服务 | 单元名称、用户/系统范围与管理权限；临时用户服务配方需要 systemd 236+ |

例如 Jupyter、模型服务可按安装环境填写虚拟环境中程序的绝对路径；VNC 模板使用 `vncserver :1 -localhost yes` 等直接命令。`/path/to/...`、模型名称、容器名和端口均为可修改示例。模板不安装软件、不初始化数据库，也不自动提权。

导入模板会替换当前草稿的名称、外观、全部动作和检查设置，保留已有服务的转发关联和执行许可。默认直接命令模板不启用自动状态映射或健康检查；「状态」动作的成功输出不等于服务已经运行。可继续按[服务检查](#服务状态健康检查与启动并连接)配置。

### 编辑命令、参数与环境

每个动作选择一种编辑方式：

- **Shell 脚本**：填写一段或多行远端脚本。
- **命令与参数**：分别填写可执行文件、参数名和参数值。参数名为空表示位置参数，参数值为空表示只有参数名；完全空白的行不保存。参数按 POSIX sh 单词引用，已有脚本切换到此模式时通过 `sh -c` 保留。

两种方式都可添加「环境变量」，例如名称 `CUDA_VISIBLE_DEVICES`、值 `0,1`。名称须以英文字母或下划线开头，后续可用数字，同一动作内不能重复。值按字面传递，空值表示空字符串；完全空白行不保存。切换编辑方式会保留变量。

变量作用于该动作：Shell 脚本的变量覆盖整段脚本，普通结构化命令只传给该命令，结构化 `systemd-run` 启动使用 `--setenv`。通过 `systemctl start/restart` 管理已安装服务时，服务进程的环境仍由远端单元配置决定。应用不读取本机同名变量，也不提供隐式模板变量替换。

远端命令使用 POSIX sh 语义。建议填写程序的绝对路径，或在脚本中明确初始化所需环境，不假定加载交互 Shell 的别名或虚拟环境。新服务默认选择「不发送本机环境变量」；源主机含 `SendEnv` 时需要保留此设置，其他不支持的来源配置仍需处理。

### 执行方式与结果

| 执行方式 | 用途 | 超时与关闭行为 |
| --- | --- | --- |
| 可视化界面（默认） | 有限时间内完成的启动、停止、查询和脚本 | 超时 1–3,600 秒；关闭输出标签只结束查看，任务继续 |
| 终端界面 | 需要输入、sudo 提示或持续运行的前台程序 | 使用独立 SSH 终端，可设 0 表示不限时；关闭活动标签会确认断开 |

从不限时切回非交互方式时，超时会改为 60 秒。专用终端独立运行所选命令，不向已打开的 Shell 粘贴脚本；应用不会把 SSH 密码交给 sudo。

每个动作可配置成功退出码和执行前确认。停止、重启及自定义操作默认要求确认；修改命令后请重新检查确认选项。操作类型用于分类和检查，不会把自行填写的脚本自动改成相应的启停命令。

执行后可在 SSH 终端面板查看实时输出、退出码或退出信号及结果；普通命令区分 stdout/stderr，专用终端合并显示。命令成功只说明满足所配置的退出码条件，服务是否运行和就绪需由检查结果或实际访问确认。认证失败且尚未提交命令时可补充凭据；结果未知的命令不会自动重试。执行中的服务不能编辑、删除或同时执行另一条普通服务动作。

### 终止前台命令与继续后台运行

通过专用终端启动的前台服务，可以从对应转发的服务菜单点击「停止」，断开该启动终端并移除标签；也可在终端按 `Ctrl+C`，或确认关闭该标签。菜单停止针对当前转发的启动终端，不额外执行停止脚本，也不影响其他终端。折叠面板、切换页面或收起窗口保持会话运行。

断开终端不能保证远端进程及其子进程已经停止；请检查实际状态。由 systemd、Docker 或其他远端管理器托管的服务，应使用对应的停止命令。

普通命令中的「终止」向当前 SSH 命令发送 TERM。收到退出回执后显示「已终止」，服务器未确认退出时会保留提示。

在 Linux 服务编辑器中，可用「使用 systemd 托管」将现有启动命令改为由 systemd 用户服务运行，保存后下次启动生效。服务器需为该 SSH 用户启用 Linger，以便最后一个登录会话退出后仍保留用户服务。关闭托管服务的输出标签时，可选择「终止服务」或「继续后台运行」。选择继续后，应用退出不会停止 systemd 单元。重新打开应用时，会按原服务配置和身份重新检查已登记的后台服务。也可从服务菜单选择「恢复运行状态」主动检查。

卡片和终端以绿色「前台运行中」显示正在执行的前台启动命令。systemd 服务按执行该命令的 SSH 用户检查单元状态。启停后的检查与目标状态不符时，输出会显示原因，可从卡片的「查看日志」读取单元日志。若提示 Linger 未启用，在服务器上用该 SSH 用户执行 `loginctl enable-linger` 后可以重新启动。旧版自动生成的托管命令也会在执行时适配。

通过 L 转发访问只监听远端回环地址的服务时，点击卡片路径旁的打开按钮。应用会使用所选转发的本机监听端口。系统单元运行状态、健康检查与转发目标 TCP 可达各有独立的检查结果。

### 管理和分享模板

画布主机卡片分为「服务」和「转发」两组。L 转发路径合在对应服务卡内，多条 L 可切换路径。转发组显示 R 和 D。点击服务名称可打开详情并执行已配置命令。服务卡提供检查状态、查看输出、编辑和删除。每条转发都有独立的启停和编辑入口，点击地址上方的转发类型可打开连接点操作卡。

从「设置 → 配置文件 → 分享选中项」选择要分享的服务。删除服务卡片时，确认框列出将同步停止并删除的本地转发和受影响的其他服务。远端服务进程继续运行。

命令正文和环境变量会保存在本机配置中，请勿包含密码、令牌或私钥正文。配置包中的服务需要明确选择后才导出；导入后默认禁用执行，核对并启用后才能使用。详见[分享远程服务命令](#分享远程服务命令)。发现主机、保存、导入和网络恢复均不会自动执行服务动作。应用启动时只恢复用户明确选择后台运行的 systemd 服务状态。

### 命令输出与容量

命令输出仅保存在本次应用内存中。主机活动日志记录执行结果类别及身份引用。清空显示只影响查看区域；关闭或清屏不取消任务。

每个任务保留最近最多 2 MiB 输出，所有任务尾部合计最多 32 MiB。超出预算优先淘汰较早已结束任务的输出，结果区显示实际保留和丢弃量；重新打开时可能只剩尾部或为空。截断不表示服务停止。交互终端使用独立的流控和滚动历史，见下节。

## VNC 远程桌面

使用 TigerVNC 模板时，点击服务卡上的「检查状态」可读取当前 SSH 账号的会话列表。卡片按配置的显示编号（例如 `:1`）和可用的 RFB 端口信息匹配会话。匹配后显示「运行中」并提供「停止」，列表为空或目标会话已失效时显示「已停止」。状态未知时仍可直接启动。检查失败后可以重新检查或查看命令输出。已有模板中保存的 `vncserver -list` 状态命令也支持此操作。

1. 在 SSH 主机上添加 VNC 服务，填写远程桌面端口（例如 `5900`），协议选 VNC。连接该服务与「此电脑」创建 L 转发，确认目标地址可从 SSH 主机访问，再启动转发。
2. 规则进入「监听中」后点击「打开服务」，选择「此应用 VNC」。点击「此次」仅用于本次，点击「总是」保存选择。也可以选择「系统默认 VNC」。以后可在「设置 → 连接 → VNC」更改客户端选择。
3. 在 VNC 窗口中按服务器要求输入密码。勾选「记住密码」后，同一转发重新分配本地端口时仍可读取系统凭据库中的密码。有关联服务时，弹窗优先显示有效的 TigerVNC 会话检查对应的用户，其次使用服务配置的 SSH 用户。转发账号可在转发详情查看。通过主机上的服务直连时，显示该服务配置关联的 SSH 用户。连接后，将指针移到窗口顶部展开工具栏，可切换全屏、调整缩放、选择画质或流畅模式，也可打开 SSH 终端和文件传输。面板中的 SSH 主机按各自的认证设置连接。

再次打开同一个桌面会选中已有标签。从顶栏中央切换或关闭桌面标签，其他桌面保持连接。macOS 上右键点击 Dock 图标可选中已打开的连接图或 VNC 窗口。

在桌面画布中使用 Ctrl+C/V（macOS 使用 Cmd+C/V）复制或粘贴文本。经典 VNC 剪贴板只支持 Latin-1，传输中文等字符需要服务端支持扩展剪贴板。

OriaSSH 也可作为系统的 `vnc://` 链接处理程序。直接打开链接时，请填写本机可达的地址。密码框优先显示与该地址和端口匹配的服务所用的 SSH 用户，也可根据唯一匹配的已添加主机显示其当前 SSH 用户。若需经 SSH 访问，请先启动对应转发，再使用其监听地址。

连接 Mac 屏幕共享时，内置客户端支持经典 VNC 密码。如果服务器仅接受 Mac 账户认证，请选择支持该认证方式的客户端。

<a id="ssh-交互终端"></a>

## 本地与 SSH 交互终端

在画布主机卡片点击「打开 SSH 终端」，会连接对应的 SSH 主机；需要时才补充各跳凭据并确认首次指纹。顶栏的「终端」打开面板。首次打开时可在空白页选择本地终端或已添加的 SSH 主机。要再开一个标签，在右上角「新建终端」的菜单中选择目标。本地终端从用户主目录启动系统 shell。同一主机也可以同时打开多个终端，最多 8 个活动终端。

在 Bash、Zsh 和 PowerShell 的交互提示符中，可以直接编辑命令。Windows 本地终端默认使用 PowerShell。连接 Windows SSH 主机时，远端默认 Shell 为 PowerShell 则沿用该版本；默认 Shell 为 cmd 且系统 PowerShell 可用时，终端会启动系统 PowerShell。需要传统命令提示符时可输入 `cmd.exe`，用 `exit` 返回 PowerShell。

补全按当前会话的 Shell 和操作系统提供建议。输入 `git sta` 可补成 `git status`。在 `docker compose` 或 `kubectl get pods -o` 后输入空格再按 Tab，可分别查看子命令和输出格式。已安装命令、别名和文件路径从当前会话查找。选择候选只编辑草稿，再按 Enter 执行。

| 操作 | 使用方法 |
| --- | --- |
| 补全与历史 | 输入前缀，按 → 接受淡色行尾建议，按 Tab 查看补全候选，按 ↑ 浏览历史。Windows 启用 PSReadLine 历史保存后，重开终端也能找回命令。 |
| 切换目录 | 点击路径中的上级目录返回，点击末级目录选择子目录。较长路径可从省略号菜单跳转。本地和远程 PowerShell 终端可从「此电脑」换盘。切换后保留输入草稿。 |
| 保存与调用命令 | 输入命令后按 ↓，选择或新建关键词并保存。在任一会话输入关键词，用方向键选中候选后按 Enter 回填，再按 Enter 执行。在「设置 → 终端」可搜索、编辑和删除本机保存的命令。主窗口终端面板右上角也提供命令库入口。 |
| 多行输入 | 按 Shift+Enter 换行，在输入区编辑整段命令，完成后按 Enter 执行。 |
| 查看与复制输出 | 当前输出默认展开。提交下一条命令后，先前的长输出收为可滚动预览。命令块的更多菜单可展开输出，也可用「复制全部」复制带提示符的命令及其保留的输出。 |

SSH 终端先申请 `xterm-256color` PTY，再启动服务器的交互 Shell；服务端拒绝时会显示错误。支持 UTF-8、ANSI 颜色、滚动、查找、清屏、远端尺寸变化及 vi 等全屏程序。Shell 的环境和权限由远端账号决定。普通交互终端固定不发送本机环境变量；包含 `SendEnv` 的来源会在连接表单中说明此设置将被忽略，无需反复开启开关。其他不支持配置仍会阻止连接；专用预设终端继续遵守服务编辑器保存的环境策略。

- `Ctrl+C` 发送远端中断，`Ctrl+D` 发送 EOF，`Ctrl+Z` 挂起前台作业；`Ctrl+U` 按远端行编辑规则处理。
- 终端右键菜单提供复制、粘贴、查找和清屏，也可用菜单键或 `Shift+F10` 打开。复制使用 macOS `Cmd+C` 或其他平台的 `Ctrl+Shift+C`。Windows 可直接按 `Ctrl+V` 粘贴，macOS 可按 `Cmd+V`。使用菜单或 `Ctrl+Shift+V` 时，如果系统限制剪贴板读取，会打开手动粘贴框。
- 多行或含控制字符的粘贴会先展示内容，确认后才发送；单次粘贴上限 256 KiB。
- `Cmd+F` / `Ctrl+F` 打开当前终端查找；Enter / Shift+Enter 查找下一个 / 上一个，Escape 返回终端。`Cmd+K` / `Ctrl+Shift+K` 清屏；普通 `Ctrl+C/D/Z/U/L/K` 保留远端语义。

标签标题前的彩色圆点表示实际会话状态：绿色已连接、灰色已结束、蓝色连接中、黄色待核对指纹/超时、红色失败；悬停标签查看文字状态。地址行只保留端点、必要的简短错误/退出信息和重连图标。

面板标题栏的「面板位置」菜单可选择靠下、靠左或靠右，并记住位置和各自的尺寸。底部拖动顶部短横条调整高度，左右拖动朝向内容区域的边缘调整宽度；聚焦分隔条后可用对应方向键、Home/End 调整。带边线的箭头用于展开/还原，面板右上角的 X 用于收起；打开/收起会沿停靠侧滑动，展开/还原会平滑调整尺寸；展开时仍能直接拉回自定尺寸。「方框加号」用于新建终端，终端标签上的 X 用于关闭该会话。折叠面板、切换页面或收起窗口不会断开会话。点标签上的 X 即可关闭空闲或已结束的会话；有命令正在前台运行时会请你确认。普通命令输出标签的关闭只结束查看。

断线、关闭终端、退出应用或更新安装都会清理对应 SSH 连接，不能保证远端进程已经停止。终端不自动重连、不重放输入；「重新连接」在原标签位置建立全新 Shell，不额外新增标签，也不重复运行已提交的预设命令。原 Shell 屏幕随新会话重置。需要跨断线保留工作时，可自行使用服务器已有的 tmux 等工具。WebView 重载会中断终端，旧屏幕不重新拼接；需要明确重新连接。

命令库将主动保存的命令保存在本机应用数据目录，供各会话共用。Shell 历史由对应的 Shell 管理。终端屏幕和输入不写入活动日志。当前屏幕保留最多 5,000 行滚动历史；界面处理较慢时暂停读取，保持终端内容完整传递。文件传输使用独立的 [SFTP 面板](#文件传输)。服务检查由下节单独配置。

### 终端组合面板

1. 打开至少两个终端。把另一个终端标签拖到当前终端的左、右、上或下侧，看到目标位置高亮后松手，即可并排显示会话。
2. 添加更多终端时，拖到组合外缘可新增一整行或一整栏，拖入某块面板内则只拆分那块。拖动分隔条可调整比例。也可以让另一个终端标签获得键盘焦点，再用 Alt+方向键将其停靠到活动面板旁，或用 Alt+Shift+方向键停靠到整组外侧。
3. 用面板标题旁的手柄重新排列，或拖回标签栏恢复为独立标签。拆分和重排会保留会话、草稿和历史输出，组合布局在当前窗口内有效。
4. 用单块面板标题上的关闭按钮结束该会话。组合标签上的关闭按钮会列出会话，确认后关闭整组。

## 服务状态、健康检查与启动并连接

在服务编辑器的「服务检查与组合启动」中配置探针。所有探针均在服务的执行主机上通过 SSH 非交互执行，`localhost` 指该主机。可以仅配置健康检查，不必添加启动命令。应用不会安装服务端组件，也不在后台持续监控。

### 配置状态判定

选择一个非交互「状态」命令作为状态探针，并关闭该命令的执行前确认。默认「仅展示输出」供人查看，服务状态保持未知；需要自动判定时，选择以下方式之一：

- **退出码映射**：分别填写运行中、已停止和异常退出码，三组不能重叠。例如已有脚本约定运行中返回 0、停止返回 3，就按此填写；不要把所有非零退出码都当作停止。
- **严格 JSON**：只接受一个完整 JSON 对象，`state` 为 `running`、`stopped`、`failed` 或 `unknown`。可选 `ready` 布尔值和最长 1,024 字节的 `message` 文本；就绪仍由独立健康探针确认。命令须满足自身成功退出码条件，不能附加日志、未知字段或重复字段。

SSH 故障、无退出码、信号结束、截断、无映射或格式错误均不会解释为已停止。单次判定输入限制为 64 KiB，展示区域的输出尾部与解析输入独立。点击「检查状态」只执行一次状态探针。

### 配置健康检查

启用健康检查，填写自己的远程检查命令，并配置就绪与未就绪退出码，例如已约定的 0 / 1。命令可以调用服务器已有的服务管理器、端口工具或 HTTP 客户端。应用只依照明确映射判断，不从自然语言猜测结果；端口可达本身不证明应用功能正常。

单次检查超时为 1–30 秒，等待间隔 1–60 秒，总等待预算 1–600 秒。只有勾选「此探针只读且可安全重复」后，启动后的等待才会重复探测；未勾选时只检查一次。不要把启动、重启、写入或其他变更命令标为可重复探针。手动「检查健康」始终只执行一次。

可启用「非交互变更命令成功后检查」：启动、重启和自定义动作成功后检查状态及健康，停止动作成功后只检查状态。原命令的结果保留在步骤列表中，后检查失败不会改写先前命令的退出码。专用交互终端结束后需手动检查。

检查记录显示服务状态、健康结果、检查时间与过期标记，默认有效期 60 秒，可调整为 1–3,600 秒。服务修订、执行主机或跳板身份变化会使旧结果过期；应用重启回到未检查。过期只影响呈现，不发起 SSH 请求，也不会自动重启服务。

### 启动并连接

先在服务编辑器的「服务检查与组合启动」中选择一个非交互启动动作，保存服务，再通过画布连线创建 L 转发，或在 D 转发中关联该服务。配置状态探针或健康探针后，从该转发的服务菜单打开「详情」，点击「启动并连接」，核对主机、脚本、探针和转发，再提交各跳所需凭据。专用终端中的前台启动不适用此组合流程，应先手动启动，再连接转发。

1. 重新执行状态探针。运行中则跳过启动，明确停止才启动；未知或异常会暂停操作。仅展示输出的探针不能用于组合判定；没有状态探针时，每次明确执行所选启动命令。
2. 启动动作最多执行一次。若有健康探针，按已授权的重复策略等待就绪；新启动并确认就绪后再刷新已配置的状态探针，确认运行中。
3. 建立所选转发。已连接或正在连接的转发会复用，不强制重启；实际目标与跳板身份必须仍匹配。没有健康探针时允许连接，但健康结果仍显示未验证。

组合操作不会启动同一服务关联的其他转发。步骤、退出码、尝试次数和错误均在 SSH 终端中显示。同一服务的操作互斥，不会积累重复点击；同一个请求在当前应用会话内去重。转发原有的「随连接执行远程命令」须先关闭，避免与服务动作重复执行。

检查失败、未知结果、超时或取消都会停止后续步骤，不自动重复启动、不自动停止服务，也不撤销已有转发。本次新建的连接提供「停止此转发」入口，旧结果不能停止后来重建的连接；连接完成前取消时，新建连接仍可能存在，应检查转发当前状态。主动停止目标转发会取消对应尚在进行的组合操作，避免稍后又被连接。停止服务与断开转发仍是两个明确操作。

要分享命令、探针和关联，请在导出时选择相应服务并核对脚本。检查记录和输出留在当前应用中。

## 配置导入与导出

配置包用于迁移工作区或分享选中的连接配置。打开「设置 → 配置文件」可导入 OriaSSH JSON 文件、迁移工作区或分享选中项。本机 OpenSSH 别名仍从「添加主机」发现。

### 导出配置

1. 选择「迁移工作区」或「分享选中项」。迁移默认勾选已添加的主机、服务和转发。分享从空选项开始，三类对象都可独立选择，包括尚未配置服务或转发的主机。
2. 选中包含脚本或远程检查命令的服务时，展开检查原文，再勾选确认包含这些命令。
3. 点击「核对清单」，查看对象数量、随附的主机和跳板、共享 SSH 登录资料。确认后点击「保存配置文件」，选择 JSON 文件的存放位置。

新版导出为 v3。配置包保留对象之间的关系，包括主机当前凭证、按主机保存的服务身份和共享登录资料。分享单条转发会随附需要的主机与跳板。要保留该转发与服务的关联，请同时选择服务。

SSH 共享登录资料包含用户名、别名和认证方式。密码、私钥路径和正文、主机信任、SSH 源文件正文、转发随连接执行的旧命令、运行状态和日志均留在本机。终端命令库、应用外观和画布布局独立保存。

### 分享远程服务命令

服务脚本原文会进入获准导出的文件。分享前展开并核对启动、停止和检查命令中的机密内容。清单列出随服务附带的主机、跳板和共享 SSH 登录资料。

### 导入配置

1. 点击「导入配置」并选择或拖入文件。支持 v1、v2、v3。每个配置包最多 2 MiB、500 台主机、1000 条转发和 256 个服务。
2. 核对主机、跳板、监听冲突和缺失的认证资料。v3 可直接勾选独立主机。所选服务或转发需要的主机以依赖形式显示。服务脚本可展开查看，每个包含命令的服务都需明确选择。如果只选择 L 转发，预览会列出为它新建的同名服务卡。新卡属于转发所在的主机，沿用端口和协议，命令为空。
3. 主机可以作为副本新增，也可以复用已添加的主机。复用 v3 主机时，为选中服务显式引用的账号选择对应的本机登录资料。转发直接使用目标主机的当前凭证。配置来源主机新增时作为手动副本。若旧包中的转发原来随连接执行远程命令，核对后可选择仅导入转发。
4. 核对将新增的对象数量并确认导入。新增对象使用新 ID，同名对象自动编号。配置发生变化时，重新打开文件核对。

导入的转发保持停止。补全本机认证资料，核对目标与主机指纹后再启动。导入的服务需要在服务卡片中「核对并启用」。端口冲突提示用于检查，原监听配置由用户调整。

## 后台运行、重连与自动启动

### 关闭窗口和退出

默认关闭窗口会收起到托盘或 macOS 菜单栏，转发继续运行；从托盘/菜单栏可恢复窗口、停止全部或退出。macOS 也可通过 Dock 恢复窗口。托盘菜单用分割线区分显示窗口、服务/终端、转发启停和退出四组。「服务命令」按服务名称展开具体命令，同一服务关联多个转发时，在其子菜单内按转发/主机分组并用分割线区分；未绑定模板不可执行。命令仍遵守现有确认、认证和执行许可，前台启动服务的停止会关闭对应终端。「终端」子菜单提供打开面板与已添加主机入口，不设新建终端菜单项；打开面板会恢复已有终端，无会话时显示本地终端和已添加的主机。点击具体主机直接打开该主机终端，必要时补充认证。

设置中关闭「关闭窗口时收起到托盘」后，关闭窗口会直接退出。「退出 OriaSSH」会清理所有会话、断开已有转发连接。单条规则的「停止」只影响该规则。

### 自动重连

规则高级参数可调整网络故障后的自动重连，默认开启，初始等待 2 秒，逐次增加至最多 60 秒，每轮最多 8 次。认证、指纹、监听及远程命令等需人工处理的错误不会通过无限重试解决。

网络恢复或系统唤醒后建立的是新的连接；浏览器、数据库客户端等原有 TCP 连接可能需要刷新或重新连接。停止规则会取消等待中的重试。

如明确启用远程命令，命令会随本地规则保存，请勿填写密码、令牌等秘密。命令默认不会在每次重连时重复执行；只有确认可以重复运行时，才开启对应选项。

### 登录启动与规则自动连接

这是两个独立开关，默认都关闭：

- 设置中的「开机自启」：登录系统后在后台启动应用。
- 规则中的「启动 OriaSSH 后自动连接此规则」：让该规则在应用启动后尝试连接。

自动连接要求目标与所有跳板都已有信任，并可使用私钥或系统 Agent 认证。需要密码、私钥口令或指纹确认时会等待人工处理；勾选「记住密码」不会放宽启动自动连接的条件。

## 应用图标

设置的「外观」中可选择跟随系统、浅色、深色、单色图标。选项只显示图标，悬停可查看名称。跟随系统以操作系统的浅色/深色外观为准，与应用主题独立；手动选择会保留到下次启动。macOS 更新 Dock 图标，Windows 更新窗口/任务栏图标及指向当前程序的已安装快捷方式；安装包中的默认图标为浅色。托盘使用独立的透明图标，macOS 菜单栏自动适配系统明暗外观，Windows 保留彩色。

## 应用更新

点击顶栏应用 Logo 打开「关于」，在「版本更新」中检查新版本。发现更新后，同一个按钮变为「下载更新」；下载期间显示进度，通过签名与版本验证后可确认安装并重启。也可在此关闭「启动时检查更新」。

下载时现有转发继续运行；安装前会列出受影响的活动任务，并清理 SSH 连接和主机测试。请先保存终端中的工作；安装后不会重放终端输入或自动恢复临时会话。检查或下载失败时可重试，也可打开发布页面手动安装。

客户端只接受更高的稳定版本。同版安装不会出现更新提示；首次安装、没有更新功能或使用旧更新公钥的开发构建，请从 [最新发布页面](https://github.com/KrisLee1/OriaSSH/releases/latest)手动安装一次。开发预览与不支持的安装形态禁用应用内更新；Windows 使用 NSIS 安装版。

## 升级与配置备份

配置包适合备份和迁移选定的主机、转发与服务模板，不能替代完整应用备份；凭据、信任、外观、布局和运行记录不随包迁移。需要保留服务模板时，导出包含服务的 v2 文件，并在分享前检查脚本和环境变量。

从较早开发构建升级时，首次写入相应服务配置前，应用可能在配置文件同目录保留以下备份；已有同名备份不覆盖：

| 文件 | 对应的升级前配置 |
| --- | --- |
| `connections.pre-commands.json` | 首次保存服务配置时的原文件 |
| `connections.pre-service-checks.json` | 尚未加入服务检查设置 |
| `connections.pre-service-sharing.json` | 尚未加入服务分享与执行许可字段 |

如需回退到较早构建，先完全退出应用，另行备份当前配置，再恢复与目标构建匹配的升级前备份。恢复旧文件会丢失升级后的配置改动；保留当前副本以便以后恢复。此操作不会回滚远端服务或替你停止远端进程。日常安装和更新无需手动处理这些文件。

## 查看状态与排查问题

先确认失败发生在哪一步：SSH 登录、转发监听、命令执行，还是实际访问服务。规则问题查看「详情」和「日志」；服务命令问题查看 SSH 终端面板的执行结果、输出及检查步骤。日志可按主机或转发筛选，也可以只显示警告。

| 看到的结果 | 表示什么 | 下一步 |
| --- | --- | --- |
| 主机测试成功 | SSH 连接、认证和主机身份校验通过 | 创建或启动转发 |
| 转发「监听中」 | 隧道入口就绪 | 用客户端实际访问目标服务 |
| 命令执行成功 | 远端命令满足配置的成功退出码 | 检查服务状态、健康或实际访问 |
| 状态「运行中」 | 最近一次状态探针判定为运行中 | 查看健康结果和检查时间 |
| 健康「就绪」 | 最近一次健康探针满足就绪条件 | 使用服务，并留意结果是否过期 |

「监听中」表示已建立监听，不证明目标应用正常；目标 TCP 可达也不代表网页、数据库或登录认证正常。D 的可达性仅表示最近一次目标请求，不代表所有代理目标。

| 现象                         | 优先检查                                                                          |
| ---------------------------- | --------------------------------------------------------------------------------- |
| 无法连接 SSH / 超时          | SSH 地址和端口是否正确、网络是否可达、跳板路线是否完整                            |
| 认证失败                     | 用户名、认证方式、密码或私钥口令；系统 Agent 是否已加载所需身份                   |
| 指纹变化或需核对指纹         | 先确认服务器身份，核对可信指纹信息                                                |
| 本机端口监听失败             | 端口是否被其他程序或另一条规则占用，监听地址是否属于本机                          |
| R 转发被拒绝                 | 远端端口占用、SSH 服务端转发权限、允许监听的地址和端口                            |
| L 已监听但服务打不开         | 目标地址应从 SSH 服务端视角填写；目标服务是否启动，端口和协议是否正确             |
| R 已监听但公网无法访问       | 是否只监听远端回环，服务端策略、防火墙、NAT 和共享 IP 端口映射是否允许            |
| D 已监听但浏览器无法访问     | 代理是否为 SOCKS5、端口是否一致、目标是否被直连规则绕过                           |
| D 访问回环地址却打开本机服务 | 浏览器绕过了代理；调整回环代理行为或改用 L                                        |
| D 用 IP 可用、用内网域名失败 | 客户端是否把目标域名交给 SOCKS5，SSH 服务端能否解析该域名                         |
| 导入后无法启动               | 补全私钥或系统 Agent，检查端口冲突、复用主机路线，重新核对指纹                    |
| 服务协议选了 HTTPS 仍报错    | 确认服务本身提供 HTTPS，检查证书及域名；协议选择不转换服务                        |
| 「打开服务」不可用           | 是否选择协议、规则是否监听就绪、配置是否需重新连接；D 与 R 远端回环没有可直达入口 |
| 找不到转发的服务入口 | 在主机卡保存服务后，从服务拖线创建 L 转发，或在 D 转发中选择「关联服务」 |
| 服务显示「执行已禁用」 | 在所属主机的服务详情中核对命令与检查设置，再选择「核对并启用」；普通编辑保存不会启用 |
| 远程命令提示找不到程序或文件 | 检查远端绝对路径、虚拟环境、工作目录和账号权限；不要依赖交互 Shell 的别名 |
| 命令成功但服务状态未知 | 默认只展示输出；需配置明确的状态映射或健康检查，不从命令成功推断就绪 |
| 「启动并连接」不可用 | 需要已启用的模板、关联转发、非交互启动动作，以及使检查入口可见的状态或健康探针；规则保留「不运行远程命令」 |
| 取消或断线后不确定服务是否停止 | 查看实际服务状态；应用不会自动重放命令，托管服务应使用对应的停止动作 |
| 来源主机不能连接             | 查看配置诊断；不支持的路由或认证语义不能直接忽略，可按实际需要另建手动主机        |

从主机卡打开日志，可按登录身份、服务、转发或异常筛选。此电脑的「历史活动」保留无法从主机卡进入的记录。应用保留最近 1,000 条运行事件，日志字段只包含事件归属、用户名、时间、状态和错误类别等运行信息。排错后仍有问题时，可通过 [GitHub Issues](https://github.com/KrisLee1/OriaSSH/issues)提供操作步骤、系统与应用版本、规则类型、错误类别和脱敏信息。不要附上真实凭据；命令输出和配置也可能包含地址、令牌等内容，分享前请检查。

## 当前功能边界

- L、R、D 均用于 TCP；D 支持 SOCKS5 CONNECT，不支持 UDP 或 SOCKS 用户认证，只允许监听 `127.0.0.1` / `::1`。
- D 不会接管系统代理或日常浏览器设置。可从菜单打开独立 Chrome/Edge/Firefox 代理窗口；使用其他客户端时需自行配置 SOCKS5。不支持 Safari。
- SSH 加密覆盖隧道部分。从 SSH 服务端到其他目标的后续连接是否加密，取决于 HTTPS 等业务协议。
- L/R 使用非回环监听可能允许其他电脑访问，应按实际使用范围选择监听地址；服务自身的身份认证仍然有效且仍需配置。
- 支持密码、私钥、系统 SSH Agent 与有序 ProxyJump，但不提供完整系统 OpenSSH 选项兼容，也不支持任意 ProxyCommand 或远端 Agent forwarding。来源配置的限制会在主机诊断中显示。
- 服务命令及模板使用远端 POSIX sh 语义；Windows 是受支持的桌面客户端，不表示模板可直接管理 Windows cmd/PowerShell 服务。
- 服务状态和健康检查按需通过远端命令执行，不提供后台持续监控或自动修复；内置模板不会安装或部署服务。
- SSH 交互终端不自动重连或重放输入，不提供终端分屏和宏录制；0.2.0 的文件传输通过独立 SFTP 会话运行。
- 配置保存在应用数据目录，凭据由受支持平台的系统凭据库另行管理；配置导出不是整个应用或系统凭据库的备份。

## 文件传输

从顶栏或 SSH 主机的文件传输按钮打开悬浮面板。面板可停靠底部、左侧或右侧并调整尺寸，三面板布局可自动适配宽高或手动选择，不阻挡主页面操作。统一入口不会自行连接主机；在右侧选择主机并连接，或从指定主机入口明确连接，必要时核对指纹和补充认证。不需要先开启转发或终端，普通文件浏览和本机传输使用独立 SFTP，会话不会执行服务命令。

左侧默认是本机，也可选择另一台 SSH 主机，右侧选择目标 SSH 主机；通过面包屑、上级、前进/后退浏览目录。点击地址栏右侧的输入图标后可编辑完整路径，再点击跳转图标或按 Enter；失焦保留输入，Esc 取消。本机面包屑最前面的「此电脑」列出实际磁盘。两侧可以分别切换列表和图标视图，搜索当前目录、多选、显示隐藏文件。列表整行可双击打开文件夹或文件预览，行空白处拖动仍可框选。右键可传输、预览、重命名、复制路径、查看属性或删除；「新建」子菜单提供文件夹与文本文件，「排序」子菜单选择字段及递增/递减，更多菜单使用相同选项。本机删除进入回收站，远端删除为不可撤销的永久删除，确认后才执行。确认后弹窗随即收起，可以继续浏览其他目录。文件传输队列中的「删除」任务显示主机、当前路径、已发现项数和已删除项数。在发起删除的窗口可从队列取消，已发出的删除请求返回后，记录显示最终结果。

Windows 本机列表默认隐藏具有隐藏/系统属性的文件和目录（例如 System Volume Information、$RECYCLE.BIN）；macOS 同时识别点文件和系统隐藏标记，「此电脑」显示可见挂载卷及外置磁盘。两者均可通过菜单的「显示隐藏文件」查看隐藏项。macOS 删除使用原生废纸篓，无需授予 Finder 自动化权限；部分系统没有「放回原处」菜单，可从废纸篓拖出恢复。

文件列表或图标区域聚焦后，macOS 使用 Return 重命名、⌘↓ 打开、⌘↑ 返回上级、⌘Delete 打开删除确认；Windows 使用 Enter 打开、F2 重命名、Delete 打开删除确认。Ctrl/⌘+A 选择当前可见项、Ctrl/⌘+C 复制完整路径、Ctrl/⌘+L 编辑地址；输入框和菜单保留原有按键。

路径较深时，中间目录收进省略号菜单，窄宽下保留根与当前目录，可直接从菜单返回任意上级。地址栏末尾集中搜索、视图和更多菜单；悬停或点击搜索图标展开筛选框，点击后可直接输入，Esc 或点击外部收起并保留筛选。视图按钮显示当前列表/网格图标。

把本机文件或文件夹拖到右栏上传，把远端条目拖到左栏下载；也可从系统文件管理器拖入右栏，或使用菜单选择文件/文件夹。跨栏始终复制，源文件保留。遇到同名冲突会自动弹窗，显示目标主机/此电脑和冲突路径，可选择跳过、保留两者或明确替换。默认仅处理当前冲突文件；勾选「所有文件按此操作」后，该任务后续冲突沿用相同操作。关闭弹窗后任务保持待处理，可点击传输记录中的「处理冲突」重新打开；多个任务依次提示。服务器不支持安全替换时会拒绝替换，不能改用先删文件再上传。

不同 SSH 主机之间优先尝试源端推送和目标端拉取，具备远端工具、互通和免密认证条件时直传，否则自动经本机内存流式中转，不生成本机中间文件。应用不会复制本机私钥/密码或开启 Agent 转发。记录会标明直传/中转方式；直传结果不明时需先核对远端停止状态，不会自动切换方式重新复制。

连接图显示两端的传输数量与状态：直传直接连接两个主机，中转经过此电脑；文件连线连接主机标题区域的独立端点，不连接转发条目。传输中显示动态连线和文件图标，暂停后停止流动，完成后移除传输连线。悬停文件连线可查看文件、方向、目标路径、实际进度、速度和剩余时间。

顶栏的布局按钮提供自动调整、横向三栏、竖向三栏和「上二下一」（上方两个文件面板，下方传输列表）。自动模式随面板实时宽高选择布局，宽矮横排、窄高竖排、比例接近时上二下一；手动模式固定布局，切换保留当前目录和选区。布局选择及各布局的分栏比例会保存，分隔条支持拖动和键盘调整。

文件浏览的列表和图标视图默认不分组。在「更多」或目录空白处的右键菜单可开启「按时间分组」，按修改日期显示；进入「更多 → 排序 → 创建时间」可改用创建日期。SFTP 未提供创建时间时，创建时间显示为「—」，对应条目归入「时间未知」。

传输列表可以直接拖动分隔条调整和收起，横向布局收起后显示窄侧栏，再次展开恢复最近尺寸。默认按传输类型分组，最新在前。开启时间分组后，文件和记录按今天、昨天、过去 7 天、本月及更早月份归组。顶部的排序和分组按钮可切换最早在前、按提交时间或源/目的主机分组，也可关闭分组。分组设置会保存。旧版的传输时间分组在升级时恢复为按类型分组，可手动重新开启。每条记录显示文件名、方向、目标、Rust 实际确认的字节和状态，提供暂停、继续/重试和取消。同一次多选提交收进一个批次项，点击最左侧叠放文件图标展开/收起，查看所选文件或文件夹的状态；目录作为一项汇总，暂停、取消和重试仍作用于整个批次。完成记录不显示空的速率/剩余时间占位。下载目标为本机时，点击下方地址文字可打开目标文件夹，地址后的空白不触发；顶部右侧清理按钮只清空已经结束且没有残留临时文件的记录。收起文件面板、切页或最小化不停止传输；退出应用或安装更新会先处理活动任务。

单项传输和展开后的每项统一为两行：首行显示文件名、大小和状态，次行紧凑显示「源主机 · 路径 → 目标主机 · 路径」，长地址省略后可悬停查看全文。目标采用实际记录的位置，包括「保留两者」后的名称，例如 `Cadence (2).txt`；编号放在文件扩展名前，目录保留完整目录名。上传的本机源路径和下载的本机目标路径均可点击打开所在文件夹，目录路径打开该目录。批次汇总显示来源数量和目标目录；空间充足时，传输中大小处显示已传输/总大小；窄项优先保留文件名和操作，仅显示总大小。结束后显示总大小，悬停或 Tab 聚焦均可查看已传输、总大小、完成/跳过数量、速度及剩余时间。「总大小」是所选文件和目录内容的大小之和，包括已跳过文件；目录尚未统计完整或旧记录没有保存的信息显示未知/未记录。鼠标位于明细上也可使用滚轮，长明细到达首尾后继续滚动整个传输列表。

预览支持 UTF-8/BOM UTF-16 文本、PNG/JPEG/WebP/GIF 图片、SVG 和 Markdown。文本默认读取 1 MiB，可追加至 5 MiB；代码支持高亮、行号、自动换行与虚拟列表。SVG 和 Markdown 可通过内容顶栏最右侧图标切换预览/源码；Markdown 支持表格、公式、提示块和结构化图表，SVG 先校验，不执行文档脚本。栅格图片限制为 20 MiB 和 4000 万像素，GIF 显示静止帧。HTML 以源码显示，PDF、Office、音视频及压缩包内容暂不提供预览。

文本内容顶栏的编辑图标可编辑完整文件，支持 UTF-8 与带 BOM 的 UTF-16，上限 5 MiB。本机和 SSH 文件均可保存，按保存图标或 Ctrl/⌘+S 提交；保留编码、BOM 和换行格式；macOS 还保留原文件的权限、ACL、扩展属性和资源叉。SVG/Markdown 可在编辑草稿与预览间切换。文件已被外部修改、只读、被传输占用或服务器不支持安全替换时，会保留草稿并提示；关闭或结束编辑前确认是否放弃未保存修改。保存过程中不关闭预览，成功后刷新列表。

应用退出后不会有常驻传输服务。下次启动后可查看上次保留的失败原因、暂停状态和待处理冲突。点击「继续」会检查原主机的 SFTP 连接。连接已关闭时，应用会重新连接，并在需要时提示认证或核对主机指纹。已完成的文件会跳过，中断时尚未完成的文件会从头传输。提交阶段断线导致结果不明时需先核对目标，应用不会盲目覆盖重试。文件面板每个目录可列出最多 20,000 项。传输大目录时可从上一级直接选择整个文件夹。准备期间队列显示已扫描项数，展开大小提示可查看累计大小和当前扫描路径。传输时可查看速率、已用时间和预计剩余时间。每批传输最多扫描 1,000 万项，单份临时路径清单最多占用 2 GiB。传输记录先显示 200 条，可继续加载。任务按提交批次暂停/取消，复制保留内容和目录结构，暂不保留源时间戳、所有者和完整权限。完整设计目标和待验证边界见[文件传输方案](changes/C003-file-transfer.md)。

返回 [项目首页](../README.md)。
