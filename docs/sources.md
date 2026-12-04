# Subscription source lifecycle / 订阅来源生命周期

## Commands / 命令

- `source add --name NAME --url-file FILE [--interval SECONDS]`: create a source UUID. FILE contains one HTTPS URL, owned by the current user, mode 600. `--url URL` is also supported but can expose tokens in shell history and process arguments.
- `source set UUID [--name NAME] [--url-file FILE] [--interval SECONDS]`: retain source identity when changing metadata or rotating the URL. Schedules a new sync.
- `source list`: show source UUID, name, status, failures and Unix timestamps; never show URLs.
- `source sync [UUID]`: fetch one or all sources immediately, even when the daemon is stopped. Active services load only source changes.
- `source remove UUID`: delete that source and its nodes. Other sources and local nodes remain.

Interval defaults to 3600 seconds, allowed range 60–86400. The daemon checks every 10 seconds and handles at most one due source per pass. Fetch/parse/save failures retain the previous snapshot and retry after 30, 60, 120, 240, 480, 960, 1920, then at most 3600 seconds. A daemon reload failure schedules another attempt in 30 seconds. `source sync` bypasses backoff once. Node transport recovery uses its existing separate retry policy.

默认每小时刷新，间隔允许 60–86400 秒；后台每 10 秒处理至多一个到期来源。失败保留旧快照，按 30 秒起步倍增至 1 小时退避；运行时加载失败 30 秒后重试。来源下载重试与节点传输恢复策略独立。

## Identity / 身份

Private `nodes.json` stores full `uuid`, `source` UUID and `upstream_id`. Local nodes have an empty source. UUIDs are random v4 and persist on disk; legacy migration assigns them once and retains `nodes.before-uuid.json`.

An upstream ID is scoped to its source. Without one, matching uses protocol/host/port, then credentials and an unchanged name only to disambiguate otherwise identical records. Unique endpoints survive password/name changes. Ambiguous changes create new identities rather than merging unrelated accounts. A simultaneous endpoint change without upstream ID cannot reliably retain identity. Local relay reimports retain protocol/ID matching and their listener port/credentials.

UUID 后缀仅用于消除输出重名；完整 UUID 才是内部主键。相同名称输出末四位，冲突时每次延长四位，直到名称唯一。名称不包含来源，原始名称不会被改写。无上游 ID 且端点同时改变时无法可靠证明仍是同一节点，会分配新身份。

Removing a node from a source snapshot removes it locally at the next successful sync. Reappearing removed nodes receive new UUIDs. Local `remove UUID` is temporary for a remotely managed node: the source can restore it on its next sync. `restore` swaps only node snapshots, not source registration; future sync reconciles the source again. Source removal spans two atomic files; ordinary save errors roll nodes back, but abrupt power loss between files is not a cross-file transaction.

## Validation and privacy / 校验与隐私

Accepted inputs: native `ss://` lists, whole-list Base64 (standard/URL-safe, with or without padding), existing servers JSON arrays, QX Shadowsocks lines, and YAML mappings with `proxies` containing native `type: ss` nodes. YAML comments and document markers are accepted. Unsupported protocols, plugins, duplicate upstream IDs, malformed items and empty enabled snapshots reject the entire refresh. Disabled JSON items are skipped. Remote relay definitions are unsupported; import trusted Papaya/SS2022 relay files locally.

HTTPS certificate validation remains enabled. Download is limited to 1 MiB, 3 seconds to connect and 8 seconds total, with at most three HTTPS redirects. Curl receives the private URL through stdin; its stderr and response bodies are not logged. Source fetches inherit environment proxy settings; they do not change machine routing. The source URL should therefore be reachable independently of newly imported nodes. DoH and node probes retain their existing physical-egress behavior.

来源 URL 和节点凭据保存在权限 600 的本地明文文件中，不是密钥保险库。状态接口省略 URL。失败不会输出响应正文或原始错误中的私密内容。来源请求遵循环境代理配置；不会改写系统路由。

## Health and verification / 健康状态与验证

Source status (`pending`, `ready`, `failed`, `reload_pending`) describes synchronization only. Native SS nodes use existing end-to-end AutoIP probes where supported and an egress interface is configured; unknown is not interpreted as unreachable. Probe cache keys include UUID, connection settings and resolved IP but exclude display name. Results persist in `autoip-health.json`, are refreshed after five minutes and expire after fifteen minutes. Credential/endpoint changes cause a fresh probe. Default and YAML outputs apply the same UUID naming and health markers through the authenticated gateway. See [metered subscriptions](subscriptions.md) for forwarding requirements and irregular refresh behavior.

Run isolated tests without real node credentials:

```bash
cargo test --locked
cargo clippy --locked -- -D warnings
python3 tests/sources.py
python3 tests/behavior.py
python3 tests/completion.py
```

The source integration test uses a synthetic curl responder and a temporary state directory. It covers background synchronization, failed snapshots, source isolation, stable identities, renames/credential rotation, duplicate output names, source URL rotation and staged-local-change isolation. It does not claim a real provider or client acceptance test.
