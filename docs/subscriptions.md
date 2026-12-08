# Metered subscriptions / 配额订阅

All subscription outputs now point to one authenticated loopback SOCKS5 gateway. This applies to the original subscription URL, additional URLs, default text and `format=yaml`. Clients select nodes as before: authentication carries both the subscription UUID and the node UUID; the latter selects exactly one upstream. The gateway never chooses another node or falls back to direct routing.

所有订阅统一经过 dohsub 转发。每个订阅独立身份、URL 令牌、入口密码；每个节点仍固定对应一个上游。客户端负责分流，dohsub 不维护第二套分流规则。同一订阅 URL 被多个客户端共用时，共用配额与刷新节奏；要分别计量，请创建多个订阅。

## Commands

```bash
# Use the development binary until this feature is released/installed.
./target/debug/dohsub subscription list
./target/debug/dohsub subscription create --name laptop --quota 10
./target/debug/dohsub subscription url SUBSCRIPTION_UUID
./target/debug/dohsub subscription quota SUBSCRIPTION_UUID --quota 20
./target/debug/dohsub subscription add-quota SUBSCRIPTION_UUID --quota 10
./target/debug/dohsub subscription revoke SUBSCRIPTION_UUID
```

All `--quota` values use G (1 G = 1024³ bytes): `10` and `10G` both mean 10 G; decimals such as `1.5G` are supported (up to nine decimal places, rounded down to whole bytes). Create/set accept `0` for unlimited. `add-quota UUID --quota 10` adds 10 G to the existing recurring cycle ceiling, preserving usage, credentials and enabled state. It requires a positive value and a finite existing quota. `quota UUID --quota 20` sets the recurring cycle ceiling, not the remaining allowance. There is no reset command. Finite quotas renew monthly on the creation anniversary; unlimited subscriptions reset upload/download at the first access or traffic operation in each new local calendar month. Existing stored quota and usage remain in bytes; they are not reinterpreted as G. `list` returns IDs, names, upload/download, quota and enabled/exhausted state, without tokens or passwords. Only `url` prints the private URL. Changes apply without restarting.

所有 `--quota` 参数统一按 G 解析，1G＝1024³ 字节。`10`、`10G` 等价，支持 `1.5G` 等小数（最多九位小数，向下取整至字节）。创建或设置时 0 表示不限额；`add-quota UUID --quota 10` 追加 10G，保留已用流量和凭据。追加值必须大于 0，不限额订阅无需追加。`quota UUID --quota 20` 设置每周期总上限。移除 `reset` 清零命令。有限额订阅按创建日期每月清零统计并恢复额度；不限额订阅按本机时区的自然月统计，每月首次查询或转发时自动清零上月计数。已有存储和 `list` 中的数值仍以字节为单位，不会按 G 重新解释。`revoke` 撤销订阅，追加额度不会恢复已撤销身份。耗尽或撤销后，新认证被拒绝，已有连接在最多约 200 毫秒的监控周期内被关闭；转发读写仍逐块检查剩余额度。

## Accounting semantics

Counters measure application payload admitted by the gateway, excluding SOCKS/SS/Papaya framing, TCP/IP and TLS record overhead added by the proxy transport. HTTPS bytes are counted as opaque payload; dohsub does not inspect content or log visited destinations. Each direction is charged before forwarding under a shared lock, so simultaneous nodes/connections cannot overspend. When a chunk exceeds remaining quota, only the remaining bytes are admitted, then the connection closes.

Usage is atomically persisted and file-synced before forwarding each chunk (at most 64 KiB). A write failure or crash after charging may leave charged bytes that were not delivered; counters intentionally never refund uncertain bytes. This favors durable quota enforcement over maximum throughput and adds disk I/O. If accounting cannot be read or written, forwarding fails closed. Restarts retain usage and the gateway port. A port collision aborts startup instead of silently changing cached proxy endpoints.

计数表示入口已经接受并扣量的载荷，不是远端确认收到的字节；写入失败或崩溃不会退回已扣字节。每块先持久化再转发，保证重启不恢复已消耗额度，代价是磁盘同步开销。计量存储故障时停止转发，避免无记录继续消耗。

Private `accounts.json` holds credentials and counters, `accounts.lock` serializes mutations, and `gateway-port.json` retains the loopback entry port. Existing private-state ownership/mode checks apply. Preserve the state directory when upgrading. Do not manually restore old usage files to a newer running instance.

## Restart recovery / 重启恢复

Subscription state is persisted when created or modified; traffic usage is committed before forwarding. Startup loads existing records instead of regenerating identities or clearing counters.

| Private state | Recovered data |
| --- | --- |
| `accounts.json` | Subscription UUIDs/names, URL tokens, gateway passwords, recurring quota, creation time, cycle boundaries, upload/download usage, revocation state |
| `config.json` | Subscription HTTP port and service configuration |
| `gateway-port.json` | SOCKS5 gateway port used by cached client entries |
| `token` | Original/default subscription token |

All files are under `~/.dohsub/` by default, or the configured `DOHSUB_HOME`; the directory is mode 700 and private files mode 600. Keep the same state directory and saved listening ports on restart. Deliberately changing the HTTP port changes the URL; deleting the state directory creates new identities. `subscription list` restores the existing quota and usage, and `subscription url UUID` returns the same URL. No re-import or manual recreation of subscriptions is required.

创建、设置或追加额度立即持久化，流量先扣量落盘再转发。正常重启或进程被强制终止后，原订阅地址、认证、总额度、已用量、无限额度和撤销状态均保留；不会自动清零或重新生成。使用相同的私有状态目录与端口即可恢复。停机时备份完整目录，可同时保留订阅身份与用量。

Regression: `python3 tests/persistence.py` uses synthetic state and an isolated foreground daemon. It verifies both graceful shutdown/restart and forced process termination/restart, including identical subscription output, URLs, credentials, added quotas, usage, exhaustion/revocation and gateway port. This tests process recovery, not a physical power-loss experiment.

## Transport and migration

The existing URL becomes the default unlimited account, preserving its token. No configured nodes are deleted. Subscription refresh delivers gateway credentials instead of upstream credentials. Existing Papaya/SS2022 backend credentials are randomized internally at daemon startup and never exported. Standard AEAD SS backends start on demand, are shared across accounts, and are removed when their node disappears. Their upstream passwords never appear in subscription output.

Forwarding requires a physical `config.interface` and an IP-literal HTTPS DoH endpoint, just like the existing independent relay. Supported TCP upstreams: Papaya, AES SS2022, and standard SS AEAD (`aes-128-gcm`, `aes-192-gcm`, `aes-256-gcm`, `chacha20-ietf-poly1305`, `xchacha20-ietf-poly1305`). UDP and obfuscation/plugin transports are not implemented by this gateway. Unsupported definitions remain stored and are reported with `transport_supported: false` in health, but are not published as bypassing direct nodes.

必须刷新客户端订阅后才能使用新计量入口。**过去已经获得的直连上游地址和密码无法由 dohsub 撤销**：旧的直连缓存仍可能绕过服务。如需对这些凭据强制执行配额，须在上游更换凭据并停止分发直连配置。新网关订阅缓存不能绕过配额，因为认证与转发阶段都会检查同一份周期用量。

The gateway binds only to 127.0.0.1. Clients must run on the same host; this feature does not expose the service to remote devices or alter Tailscale/system routing.

## Irregular subscription refresh

Valid authenticated GETs, for either output format, share one cadence per subscription UUID. HEAD, invalid tokens/hosts/origins and unsupported queries do not trigger source fetches. After at least three intervals establish a stable cadence, a gap that differs from the median by more than one third plus two seconds triggers a source refresh. Intervals under three seconds do not train the baseline; regularity allows 20% plus two seconds jitter and requires a median of at least five seconds.

Refresh requests coalesce across subscriptions, with a global 60-second cooldown. The source worker wakes immediately; the HTTP response waits at most nine seconds for the current batch, then returns the available snapshot. Download failures preserve previous nodes. Already-failing sources respect their retry deadlines. Large/slow batches may finish after the response; the next client fetch sees the new snapshot. Regular scheduled source refresh remains enabled independently.

异常刷新是一种启发式判断，不能证明用户手动操作或节点故障。新身份需要先积累至少三个稳定间隔；共享 URL 的多客户端会混合节奏。请求合并与 60 秒冷却防止重试风暴；HTTP 最多等待 9 秒，失败或超时仍返回可用旧快照。

## Readable statistics and monthly cycles / 可读统计与月度周期

`subscription list` preserves raw `upload`/`download` byte fields and adds
`upload_gb`, `download_gb`, `total_gb` (six decimal places, 1 GB = 1024³ bytes),
`created_at`, `period_type`, `period_start` and `period_end`.
Dates include the host's local UTC offset. Unlimited subscriptions use calendar
months. Finite subscriptions renew on their creation day and local time each
month: usage resets to zero and the full configured quota becomes available.
Unused allowance does not carry over. Short months clamp to their last day
without shifting the original anchor (January 31 → February 28 → March 31).
Quota additions raise the recurring ceiling, preserving current usage.

Rollover is persisted under the charging lock on the first access or transfer
after the boundary. Restart catches up across missed cycles; concurrent transfers
cannot reset twice. Revoked subscriptions remain revoked. Changing quota mode
preserves usage and selects the corresponding current window.

不限额订阅按自然月统计；有限额订阅从创建日期和时间起，每月同日同时间续期。
例如每周期 10G，本期已用 8G，下期统计归零，可用额度恢复为 10G，不结转剩余 2G。
追加 5G 会将本期及以后每期的上限改为 15G。
月末不存在对应日期时使用当月最后一天，后续仍按原创建日计算。

首次迁移保留已有用量。缺少创建时间的旧有限额订阅使用已有统计起点；
连统计起点也没有时使用迁移时间，无法重建未知的历史创建日期。
订阅身份、URL、凭据和启用状态保持不变。已结束周期的计数不归档。

### Nginx 自适应订阅入口示例

**版本要求：安装或升级时，使用 Nginx 官方 Stable 分支的最新补丁版本，并核对适用于该部署的安全公告，确认已包含相应修复。** 可用 `nginx -v` 查看安装版本。[官方下载页](https://nginx.org/en/download.html) · [官方安全公告](https://nginx.org/en/security_advisories.html)

以下示例放在 Nginx 的 `http` 块内。假设上游 HTTPS 入口已终止 TLS，并将原始域名传给本机 Nginx。替换示例域名、监听端口和 dohsub 的本机订阅端口。节点端口 `8443` 需要单独配置 TLS 转发到 dohsub 的 SOCKS5 网关。

```nginx
server {
    listen 127.0.0.1:18080;
    server_name subscriptions.example.com;
    if ($host != subscriptions.example.com) { return 403; }
    access_log off;

    location ~ ^/sub/[A-Za-z0-9_-]+/nodes\.conf$ {
        limit_except GET { deny all; }
        proxy_set_header Host 127.0.0.1:18000;
        proxy_set_header X-Dohsub-Host $host;
        proxy_set_header X-Dohsub-Port 8443;
        proxy_set_header X-Dohsub-Tls true;
        include /etc/nginx/snippets/dohsub-ingress-key.conf;
        proxy_pass http://127.0.0.1:18000;
    }

    location / { return 404; }
}
```

用 `openssl rand -hex 32` 生成专用随机密钥。将其保存为 dohsub 状态目录中的 `ingress.key`，由服务用户持有，权限设为 `0600`。在受限读取的 Nginx snippet 中写入 `proxy_set_header X-Dohsub-Key <同一密钥>;`。部署后运行 `nginx -t`，通过再重载。直接从回环地址拉取订阅的 Mihomo 客户端继续使用本机网关。
