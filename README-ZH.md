简体中文 · [English](README.md)

<p><img src="assets/logo.svg" alt="dohsub 标志" width="180"></p>

# dohsub

**私有域名解析，自动更新订阅。** 用 Rust 实现的本机常驻工具，把域名形式的 Shadowsocks 节点转为持续更新 IP 的 Quantumult X 本地订阅。

![dohsub — DoH 解析、本地订阅与代理节点管理](assets/banner.svg)

- 使用可配置的 HTTPS DoH 解析服务商私有域名，无须修改系统 DNS。
- 导入完整 QX 节点、`ss://` 链接或 servers JSON 数组，不依赖特定服务商客户端。
- 修改先保存，确认后再加载；有效 IP 尽量保持稳定，解析失败自动退避重试。
- 仅监听本机回环地址，订阅使用随机令牌；隐藏目录 `~/.dohsub/` 权限 700，私有文件权限 600。

## 安装

通过 Homebrew 安装稳定版：

```bash
brew install leo1394/dohsub/dohsub
```

Homebrew 直接下载对应平台的成品并校验 SHA256。Apple Silicon 发布包包含转接引擎，具体大小以发布附件为准，稳定版安装无须编译，也不需要 Rust/LLVM。macOS 使用系统 `curl`；Linux 需要运行时 `curl`。发布文件覆盖 macOS/Linux arm64/x86_64；macOS 发布包要求 12+（内置 Go 1.26 引擎的最低版本），Linux GNU 构建目标为 glibc 2.35+。已验证当前 Apple Silicon Mac 的原生安装，以及通过 Rosetta 执行 Intel 版本命令；Linux 原生运行和旧系统兼容性尚未验证。

已安装的用户更新：

```bash
brew update
brew upgrade leo1394/dohsub/dohsub
```

源码构建需要 **Rust 1.94+** 和 Go。

在本项目目录执行，无须 Homebrew：

```bash
./install.sh --source
export PATH="$HOME/.local/bin:$PATH"
export MANPATH="$HOME/.local/share/man:${MANPATH:-}"
```

也可以先构建，再安装可信的本地二进制：

```bash
cargo build --release --locked
./install.sh --binary ./target/release/dohsub --prefix "$HOME/.local"
```

`--binary` 信任提供的文件，不能证明下载来源。安装器会先准备二进制、手册和补全，再替换命令；保留 `bin/dohsub.previous`，安装后版本核验失败则恢复旧命令。多个配套资源不构成原子事务。

需要从 master 构建未发布代码时，显式指定 `--HEAD`（需要 Homebrew Rust 和 Go 构建工具链）：

```bash
brew install --HEAD leo1394/dohsub/dohsub
```

使用 `./install.sh --version X.Y.Z` 安装指定版本，或执行 `./install.sh` 安装最新稳定版。下载需要对应平台的二进制及同一版本的 `SHA256SUMS`；缺少发布文件时安装失败。

## 创建第一个订阅

需要可用的 DoH 地址，以及含真实加密方式和密码的完整节点配置。不要把密码、订阅令牌提交到仓库或发送到聊天。

```bash
dohsub config set --doh https://your-provider.example/dns-query
chmod 600 "$HOME/Downloads/nodes.txt"
dohsub import --file "$HOME/Downloads/nodes.txt"
dohsub start
dohsub copy-resource
```

`start` 校验 DoH 响应后启动后台进程，并打印**私有订阅地址**。`copy-resource` 把完整订阅配置行复制到剪贴板。粘贴到 QX 的 `[server_remote]`，保存并手动刷新订阅。生成的节点名称带 ` · AutoIP` 后缀；工具不会选择 QX 策略组或切换当前节点。

默认端口 **55355**。默认或缓存端口被占用时向上递增，例如其他本地服务正在使用该端口；显式 `start --port 55355` 遇到占用则失败。成功选中的端口会缓存。如果端口变化，请重新复制订阅配置行并更新 QX。

```bash
dohsub start --doh https://your-provider.example/dns-query --port 55356 --import nodes.json
dohsub config --list
dohsub config set --interface en0   # 可选：DoH 请求使用的出口网卡
dohsub config set --clear-interface
```

`config --list` 隐藏 URL 查询参数值。缓存配置的修改在下次启动或重启时生效。服务会在命令退出后继续运行，**不会自动注册开机或登录启动**。

## 常用命令

| 命令 | 行为 |
| --- | --- |
| `import --file FILE [-y]` | 从私有文件导入，逐项显示成功与失败 |
| `add [--domain HOST] [-y]` | 从剪贴板导入完整配置；全部成功后清空剪贴板 |
| `status` | 查看运行/停止状态、PID、监听地址、节点加载/发布数量及已保存配置概况；只读，不输出凭据 |
| `list` | 查看暂存节点、运行中发布数量及重试状态，不显示密码 |
| `refresh` | 加载暂存节点，并立即安排一轮 DNS 刷新；QX 仍需另外刷新 |
| `remove [UUID_OR_TAG ...]` | 按多个 UUID 或唯一原始名称批量删除。不传参数时用方向键或 j/k 移动，f/空格切换勾选，F 勾选切换后下移，A 全选或清空，q/Esc 取消。回车核对清单后输入 y 才删除，默认取消；一次 restore 可恢复整批。 |
| `restore` | 与上一次修改前的节点快照交换，运行中立即加载 |
| `restart` / `stop` | 仅管理 dohsub 后台进程 |
| `copy-resource` | 重新复制含私有令牌的本地订阅配置行 |
| `version` / `--version` | 固定两行版本和仓库地址 |
| `upgrade [-y]` | 查询 GitHub 稳定版，确认后更新受支持的安装 |
| `help config set` | 查看嵌套帮助，不初始化配置 |

节点使用持久 UUID。重新导入优先匹配上游 ID，否则按无歧义的协议与端点匹配，同端点通过凭据区分。名称不作为身份主键，匹配成功时改名保留 UUID。其他已有节点保留，使用 `remove UUID` 明确删除。允许同名节点，完全相同的输入记录仍会报失败。部分导入成功会保存合法节点，并返回退出码 **1**。绿色勾表示配置被接受；“已发布”表示取得公网 IPv4，都不表示已完成代理握手测试。

运行中导入会先保存，再询问是否立即加载。只有 `y`/`yes` 或 `-y` 会加载；空输入、EOF、非交互运行均仅保存。之后可执行 `refresh` 或 `restart`。`start --import FILE` 启动失败时，已接受的节点可能保留为暂存状态，不会误报服务启动成功。

[输入格式示例与架构](docs/design.md)。`restore` 只恢复节点，不恢复配置或 DNS 缓存。

## 资源与安全边界

```mermaid
flowchart LR
    File[QX / SS / servers JSON] --> Staged[私有暂存节点]
    Staged -->|确认 / refresh / restart| Active[运行快照]
    Active --> Scheduler[TTL 与退避调度]
    Scheduler -->|HTTPS GET · DNS wire| DoH[服务商 DoH]
    DoH --> Cache[公网 IPv4 缓存]
    Active --> HTTP[本机订阅服务]
    Cache --> HTTP
    HTTP -->|令牌认证 · HTTP| QX[Quantumult X]
```

使用阻塞 I/O，等待下一次 DNS 截止时间或控制请求；相同域名合并解析。读取订阅不触发 DNS 查询。只有到期解析时才短暂启动 `curl`，没有常驻 TLS 客户端进程。[调度与持久化说明](docs/design.md)。

上游使用公网 IPv4 与 RFC 8484 GET DNS-wire DoH 接口。全部订阅经统一计量入口，独立引擎执行标准 SS AEAD、SS2022 和 Papaya TCP 转发。TLS 证书校验保持开启；工具不配置 TUN、不修改系统 DNS，也不修改 Tailscale。

节点和 DoH 地址存放在仅当前用户可读的明文文件中，并非 Keychain 或保险库。掌握订阅地址或当前系统账号的人能读取节点密码，请勿把地址贴进日志。HTTP 拒绝外部 Host/Origin，不适合直接暴露到局域网或公网。解析失败时仅发布仍有可用地址的节点；全部不可用时返回 HTTP 503，让客户端保留旧订阅。原生节点之前解析的 IP 最多允许在 TTL 过期后继续使用 15 分钟；转接上游地址只在 TTL 内使用。

剪贴板在 macOS 使用 `pbpaste`/`pbcopy`；Linux 使用 `wl-paste`/`wl-copy` 或 `xclip`，依赖图形会话。

## 帮助、手册与补全

```bash
dohsub --help
dohsub help import
man dohsub
```

安装器和 Formula 均安装 Bash/Zsh/Fish 补全；不会修改 shell 启动文件，需要自行启用：

```bash
# Bash
source "$HOME/.local/share/bash-completion/completions/dohsub"
# Zsh：放在 ~/.zshrc 的 compinit 之前
fpath=("$HOME/.local/share/zsh/site-functions" $fpath)
autoload -Uz compinit && compinit
# Fish
source "$HOME/.local/share/fish/vendor_completions.d/dohsub.fish"
```

Homebrew 使用自身的手册和补全目录。独立安装可指定 `--prefix 绝对路径`，相应调整 PATH、MANPATH、补全路径；MANPATH 尾部保留冒号，继续搜索系统手册。

`upgrade` 使用 HTTPS 查询稳定版，按 SemVer 比较，排除预发布版本，不自动降级。取消升级成功退出且不修改安装；非交互更新需要 `--yes`。发布元数据缺失、无效或网络查询失败会报错。Homebrew 安装由对应 Formula 更新；Formula 落后于上游时明确停止。独立安装要求安装器的归属标记及匹配的 SHA256。直接运行源码目录二进制时请手动重新构建、安装。[发布清单](docs/releasing.md)。

## 开发验证

```bash
cargo test --locked
cargo build --locked
python3 tests/behavior.py
python3 tests/completion.py
```

行为测试使用临时配置和安装目录、虚构节点、模拟 DoH/Release、回环监听，不修改现有本地服务或真实 QX 设置。补全测试会报告缺失的 shell。可通过 `DOHSUB_TEST_BINARY` 指定 Release 二进制，通过 `DOHSUB_HOME` 隔离所有运行状态。

[本次验证结果](docs/validation.md)。

提交修改时附上必要的行为验证，不把凭据写入测试。Rust 程序使用 [MIT 许可证](LICENSE)，内置独立引擎使用 [GPL-3.0-or-later](relay-engine/LICENSE)。

## 协议转接（开发构建）

源码构建需要 Rust 和 Go。Cargo 将对应平台的独立 GPL 转接引擎内置到主程序；
稳定版二进制安装不需要编译器：

```bash
cargo build --release --locked
```

使用开发构建的 `target/release/dohsub import --file FILE` 导入权限为 600 的
Papaya/SS2022 节点 JSON 数组。节点采用合并导入，不清空已有配置。
每个转接节点使用稳定的回环监听端口及独立认证，固定连接该上游。
转接配置变化后需要 `target/release/dohsub restart`；配置未变时可正常刷新。
端口冲突会阻止启动，不会改选其他上游。原生 Shadowsocks 节点及 AutoIP 输出保持兼容。

转接引擎支持标准 SS2022 与默认 Papaya 参数的 TCP CONNECT，不支持的参数会报错。
需要显式指定物理 `--interface`，以及以 IP 为主机地址的 HTTPS DoH 端点，
证书校验保持开启。上游经 DoH 解析，缓存只在 TTL 内有效，IPv4 连接绑定指定接口。
解析或绑定失败时不会回退到系统 DNS 或未绑定的连接。这能降低 TUN 回环风险；
与具体隧道产品的独立性仍需验证实际路由。

生成的转接节点禁用 UDP，不自动换节点或回退直连。每节点默认最多 256 个并发连接，
连接连续五分钟无有效读写才会超时关闭；任一方向有活动都会续期，不再限制活跃连接的总时长。引擎入口失效时不再向新订阅发布，重启服务可尝试恢复。

转接入口仅绑定 `127.0.0.1`，因此 QX 必须运行在同一台 Mac 上。
发布二进制内置转接引擎，运行时释放到私有状态目录，以内容摘要命名并校验。
可运行 `dohsub relay-license` 查看许可证。
Linux 的接口绑定可能需要 `SO_BINDTODEVICE` 权限，失败时不会回退未绑定连接。
独立引擎使用 GPL-3.0-or-later，见 `relay-engine/LICENSE` 和 `relay-engine/UPSTREAM.md`。

## 显式协议与统一订阅

DoH 是域名解析方式，不是节点传输协议。节点使用 `protocol` 指定协议，
`delivery` 保留导入和内部后端分类语义，所有订阅输出统一经过计量网关；QX 独立负责业务流量分流。

| protocol | delivery | dohsub 的处理 | QX 收到的节点 |
| --- | --- | --- | --- |
| `shadowsocks` | `native` | DoH / IP 刷新与按需 SS AEAD 转发 | 本地认证 SOCKS5 |
| `ss2022` | `native` | DoH / IP 刷新与按需 SS2022 转发 | 本地认证 SOCKS5 |
| `ss2022` | `relay` | 独立引擎执行标准 SS2022 TCP 握手 | 本地认证 SOCKS5 |
| `papaya` | `relay` | 独立引擎执行 Papaya TCP 协议 | 本地认证 SOCKS5 |

默认情况下 `shadowsocks` / `ss2022` 使用 `native`，`papaya` 使用 `relay`。
不支持的协议、组合或参数会报错。旧版 `hostname/encryption/password` JSON、
QX Shadowsocks 文本、`ss://` 继续兼容。Papaya 输入使用 `protocol: papaya`，
这是独立的协议变体，不是标准 SS2022。

一个私有 JSON 数组可以同时包含以下配置。示例密钥仅为占位，需替换成真实节点密钥：

```json
[
  {
    "protocol": "shadowsocks", "delivery": "native",
    "host": "legacy.example.com", "port": 443,
    "method": "chacha20-ietf-poly1305", "password": "REPLACE_ME",
    "alias": "Legacy"
  },
  {
    "id": 102, "protocol": "ss2022", "delivery": "native",
    "host": "standard.example.com", "port": 443,
    "method": "2022-blake3-aes-128-gcm",
    "password": "AAAAAAAAAAAAAAAAAAAAAA==", "alias": "SS2022 native"
  },
  {
    "id": 103, "protocol": "ss2022", "delivery": "relay",
    "host": "standard-relay.example.com", "port": 443,
    "method": "2022-blake3-aes-128-gcm",
    "password": "AAAAAAAAAAAAAAAAAAAAAA==", "alias": "SS2022 relay"
  },
  {
    "id": 104, "protocol": "papaya", "delivery": "relay",
    "host": "papaya.example.com", "port": 443,
    "alias": "Papaya", "params": {},
    "auth": {
      "server_key": "AAAAAAAAAAAAAAAAAAAAAA==",
      "user_key": "AAAAAAAAAAAAAAAAAAAAAA=="
    }
  }
]
```

标准 SS2022 当前支持 `2022-blake3-aes-128-gcm` 和 `2022-blake3-aes-256-gcm`；
Base64 解码后每个密钥分别必须是 16 或 32 字节。扩展身份头使用
`password: "server_key:user_key"`，也支持标准单密钥形式。

```bash
chmod 600 nodes.json
./target/release/dohsub import --file nodes.json
./target/release/dohsub restart
```

转接节点 `id` 必须在同协议的导入集合中保持唯一且稳定。重新导入时按协议与 ID
匹配并保留 UUID、已有监听端口和入口认证，允许更新名称；文件未列出的节点不自动删除。
所有节点共用原订阅 URL。每个 SOCKS5 入口固定一个上游，没有自动换节点或直连回退。
统一入口由本地引擎执行 SS2022 握手，客户端连接带认证的 SOCKS5 节点。

转接节点备份可使用 `listener` 对象指定 `port`、`username`、`password`、`tag`，
以便在全新状态目录恢复相同入口。该配置包含私有凭据；监听仍限定为回环地址，
未知入口字段会被拒绝。重新导入已有节点时保留当前入口设置。

## 统一转发与订阅配额

所有输出（包括 AutoIP 节点）统一使用本地 SOCKS5 认证入口。每个订阅有独立 URL 和凭据，上传＋下载共用按创建日期每月恢复的配额，不限额订阅按自然月统计，支持手动追加（--quota 单位为 G）。节点 UUID 仍固定对应原上游。现有 URL 保留，但客户端必须刷新缓存；dohsub 无法撤销过去已经分发的直连上游密码。

```bash
dohsub subscription create --name laptop --quota 10
dohsub subscription list
dohsub subscription url SUBSCRIPTION_UUID
dohsub subscription add-quota SUBSCRIPTION_UUID --quota 10
```

建立稳定轮询节奏后，异常间隔的有效订阅刷新会触发来源同步，并进行合并与冷却。[计量口径、转发要求、迁移限制和刷新规则](docs/subscriptions.md)。

## 订阅来源与稳定身份

```bash
chmod 600 "$HOME/Downloads/subscription-url.txt"
dohsub source add --name provider-a --url-file "$HOME/Downloads/subscription-url.txt" --interval 3600
dohsub source sync
dohsub source list
# 更新订阅 URL，保留来源和节点身份：
dohsub source set SOURCE_UUID --url-file "$HOME/Downloads/subscription-url.txt"
dohsub source sync SOURCE_UUID
dohsub source remove SOURCE_UUID
```

URL 文件只放一条 HTTPS 订阅地址。服务运行时自动刷新，也可在停止服务时手动同步。支持原生 SS/SS2022 链接列表、整个列表的 Base64、已有 servers JSON 数组，以及只包含无插件 `type: ss` 的 YAML `proxies` 列表。远程转接配置、混有不支持协议的订阅整批拒绝；本地 Papaya/SS2022 转接导入继续支持。

来源和节点分别持有持久 UUID。不同来源允许同名；输出同名节点时使用 `香港01 · a7f2`，UUID 后四位仍冲突则延长后缀，不显示来源名称。AutoIP 与健康标记放在其后，例如 `香港01 · a7f2 · AutoIP · unreachable`。默认输出和 `?format=yaml` 命名一致。`list` 显示完整 UUID，同名删除必须指定 UUID。

刷新只替换对应来源的节点快照。下载、解析或校验失败保留旧节点，并退避重试；来源失败不会直接把全部节点标为不可达。原生节点接入现有 AutoIP 实测，结果按 UUID 与连接参数持久化，15 分钟失效；不支持的探测选项报告 unknown。订阅下载成功不代表节点网络可用。自动同步不会加载尚未确认的本地节点修改。

上游 ID 或无歧义端点保持不变时，重排、重启、改名、凭据更新均保留 UUID。没有上游 ID 时，端点变化或共享端点无法明确对应可能产生新 UUID。保留私有状态目录才能保留身份；删除后重建来源会产生新身份。旧节点自动迁移一次，备份为 `nodes.before-uuid.json`。[来源生命周期与限制](docs/sources.md)。

## Papaya 协议处理流程

Papaya 基于 SS2022 TCP 加密流与扩展身份头，使用独立的密钥派生上下文，
并对首个加密请求增加 ASCII 封装。服务端与客户端必须使用一致的派生参数和封装格式。

```mermaid
flowchart LR
    subgraph Standard[标准 SS2022]
        S["SS2022 加密流<br/>标准派生上下文"] --> SR["SS2022 服务端"]
    end
    subgraph Papaya[Papaya]
        P["SS2022 加密流<br/>Papaya 派生上下文"] --> E["ASCII 外层封装<br/>仅首个请求"] --> PR["Papaya 服务端<br/>先解封装，再解密"]
    end
    classDef difference fill:#fff3cd,stroke:#b8860b,color:#222;
    class P,E difference;
```

ASCII 外层封装只用于首个加密请求；后续请求数据和响应不重复使用该封装。

1. **准备密钥与目标地址**：将服务端 PSK 和用户 PSK 从 Base64 解码为原始密钥。
   `2022-blake3-aes-128-gcm` 对应 16 字节密钥，
   `2022-blake3-aes-256-gcm` 对应 32 字节密钥。请求包含最终目标地址和端口。
2. **构造加密请求**：生成连接随机盐，构造 SS2022 扩展身份头及加密请求头。
   身份密钥使用 BLAKE3 上下文 `papaya v1 identity subkey` 派生；
   会话密钥使用 `papaya v1 session subkey` 派生。
   请求头携带协议所需的时间戳、目标地址与内层填充信息。
3. **构造外层首包头**：生成 6 字节随机 nonce。构造 9 字节头，依次包含
   1 字节版本号 `1`、4 字节大端请求长度、4 字节大端外层填充长度。
   将服务端 PSK 与 nonce 拼接，使用 BLAKE3 上下文
   `papaya v1 envelope header mask` 派生掩码，取前 9 字节与该头逐字节异或。
4. **编码并发送首包**：按顺序拼接 `nonce + 掩码头 + 原始加密请求 + 外层填充`，
   使用字母表 `0123456789abcdefghijklmnopqrstuvwxyzABCDEFGHIJKLMNOPQRSTUVWXYZ-_`
   进行 Base64 编码，不添加 `=`，随后发送编码结果。
   外层填充与 SS2022 请求内部的填充相互独立。
5. **传输后续数据**：上述 ASCII 封装仅应用于首个加密请求。
   后续数据与响应使用 Papaya 派生上下文对应的 SS2022 加密流处理。
   接收端按相同参数解密并校验加密记录。

上述流程描述 TCP 传输。与标准 SS2022 相比，Papaya 的差异在于密钥派生上下文
和首包外层封装；仅使用相同加密算法或拼接双密钥不能获得协议互通。

### 服务监督

登录或开机启动应让服务管理器直接运行 `dohsub run`，监督实际服务进程。异常退出会重启，显式 `stop` 保持停止；配置了监督入口后，`start/restart` 也交给服务管理器。详见[服务监督配置](docs/supervision.md)。

### 中继 DNS 恢复

DoH 临时传输失败在 10 秒总预算内重试，DNS 在 TTL 到期前刷新，失败后退避重试。刷新期间继续使用有效缓存，拒绝过期、私有及 fake IP 地址。`dohsub status` 分别显示 DNS 有效期和最近一次上游连接结果；仅有本地监听不再视为可发布节点。建连连续失败后按节点退避（2 秒至 1 小时），最后一次仍失败则停止自动恢复；有容量上限的私有诊断日志可跨重启保留。详见 [DNS 恢复与中继状态](docs/resilience.md)。

可在私有 `config.json` 中设置 `relay_max_connections`（每节点默认 256，
范围 16–4096，重启后生效）；旧配置自动使用默认值。超限连接关闭并计数，不切换节点。
`/health` 按节点提供 `active`、`peak`、`limit`、`rejected`、分类 `failures`、
`closed`、`last_failure` 和 `last_error`。计数覆盖当前服务运行期间，成功连接不清除
故障历史。上传/下载错误表示传输方向，不能单独判定是哪端故障；正常 EOF 和空闲超时
单独统计，不计为传输故障。这些指标用于诊断，不触发自动换节点。

### 订阅输出格式

`/sub/<token>/nodes.conf` 保持现有 Quantumult X 输出；增加 `?format=yaml`
可取得兼容 Mihomo provider 的 YAML `proxies:` 列表。两种输出使用相同的可用节点
和 DNS 缓存。所有节点输出为带独立订阅认证的本机 `socks5`，禁用 UDP。
YAML 使用 JSON 流式映射保证字符串安全转义，不输出上游凭据。
不支持转发的配置保留在本地，但不发布直连替代节点。遇到无法转换的选项或重复输出名称返回 HTTP 422，
不静默改变节点含义。未知、空值或重复查询参数返回 HTTP 400；无可用节点时均返回
HTTP 503。中继客户端须与 dohsub 同机运行。输出包含节点凭据，请保密订阅令牌。

AutoIP 经 HTTPS 实测确认不可用后，订阅名称增加 ` · unreachable`，可供客户端按名称过滤；恢复后刷新订阅即可恢复原名。检测范围和限制见 [恢复与探测说明](docs/resilience.md)。

发现新版本时，`dohsub upgrade` 会询问是否升级；输入 `y` 或 `yes` 自动执行，非交互环境需显式传入 `-y` 或 `--yes`。Homebrew 安装仍交给 Homebrew；手动复制到 `PREFIX/bin/dohsub` 的程序可原位升级并补齐安装标记，按系统/架构选择二进制，安装前校验二进制和安装器摘要。路径不明确或 `/usr/bin` 等系统安装则给出当前平台的手动命令。保留节点配置；升级可执行文件不会自动重启正在运行的服务。
