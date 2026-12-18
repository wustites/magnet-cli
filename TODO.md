# TODO

## P1 修复已复现的搜索问题

- [x] 保留分页中途失败前已取得的结果。
  - 本地复现：仅启用 Torznab，第一页返回 1 条匹配结果，第二页返回 HTTP 503。请求两页时输出 `[]`，退出码为 4。
  - 检查 [Torznab](src/providers/feeds.rs)、[Knaben](src/providers/knaben.rs)、[Bitsearch](src/providers/bitsearch.rs) 和 [BtGoogle](src/providers/btgoogle.rs) 的分页循环，以及[调度层](src/search.rs)的整源超时处理。
  - 验收：上述场景应输出第一页结果并返回 0，stderr 标明失败的源和页码。补测后续页解析失败、超时及首页失败，首页失败时沿用现有[退出码规则](docs/scripting.zh-CN.md)。
  - 实现：Provider 新增 `search_pages_outcome`/`ProviderOutcome`，分页逐页 race 生效截止时间，后续页失败返回部分结果与 `page N` 警告并计为已响应；CLI 覆盖四源后续页 HTTP/解析失败、第二页与首页超时及总截止时间保留已取页。

- [x] 区分 BtGoogle 正常空结果和无法识别的页面。
  - 本地复现：仅启用 BtGoogle，HTTP 200 返回 `<html>maintenance</html>` 时，[解析器](src/providers/btgoogle.rs)返回空列表，CLI 退出码为 1，且没有警告。
  - 验收：用离线样本覆盖正常结果、明确的空结果、维护页和未知结构。单源搜索时，正常空结果返回 1，无法识别的页面返回 2 并打印警告。单条损坏的记录仍不影响其他有效结果。
  - 实现：按实测页面区分——有结果行、明确空结果（`No results for` / `<div class="empty">`）或无法识别（解析错误）；空结果页与越界页样本来自线上真实响应结构并固化为离线测试。

## P1 诊断功能提案

- [x] 设计搜索源健康检查命令 `magnet doctor`。
  - 支持按源检查，区分正常响应、无匹配、超时、HTTP 错误和解析失败。输出不暴露 API 密钥或带凭据的 URL。
  - 实现：`magnet doctor [--source ...] [--query TERM] [--timeout SECS] [--json]`，状态 `ok/empty/timeout/http_error/network_error/parse_error`，含原始条数与耗时；退出码 0 全响应、1 部分失败、4 全网络类失败、2 全含解析类失败、3 参数错误。

## P2 行为核对与优化

- [x] 统一 `--deadline` 的实现与说明。当前[计时范围](src/search.rs)覆盖排队和请求，[命令帮助](src/cli.rs)描述为整条命令。确定是否包含聚合、写入和输出，同步中英文文档并补充边界测试。
  - 结论：`--deadline` 只约束搜索阶段（排队源与在途分页，含在途页的取回），不约束其后的聚合、快照写入与输出；帮助文本、`SearchOptions` 文档与中英文 README/脚本/教程已同步，并补排队未启动、在途页保留两类边界测试。
- [x] 增加可选的逐源耗时和结果统计。区分原始条数、无效条数和标题不匹配条数，保持现有 JSON、JSONL 和磁力链接输出兼容。
  - 实现：`search --stats` 向 stderr 输出逐源耗时与 `raw/invalid/unmatched/kept`（失败源输出 `failed: MESSAGE`，部分分页标注 `(partial)`），stdout 各格式不变；库侧见 `SearchReport.provider_stats`。
- [x] 基准测试[去重逻辑](src/search.rs)。比较逐次合并与合并结束后统一重建磁力链接的耗时，验证标题优先级、来源和 tracker 集合保持一致。
  - 实现：`benches/dedup.rs`（`cargo bench --bench dedup`，无新增依赖）断言新旧输出逐字段一致；60,000 行中位耗时由逐次重建约 153 ms 降至合并后统一重建约 42 ms，故正式逻辑已切换为延迟重建。
- [ ] 评估按查询缓存结果及过期时间（TTL）。明确缓存键、刷新和部分失败处理，保留 `get` 读取最近一次搜索快照的语义。
  - 评估结论（暂不实现）：缓存键至少需含规范化查询、源集合、页数、标题过滤开关及各源配置摘要；TTL 应短（分钟级）且允许 `--pages`/源变化时失效；部分失败的源绝不能写入缓存或应单独标记来源与时间戳。实现前需先定产品语义：按查询缓存与 `get` 的“最近一次搜索快照”并存时，快照仍只代表最近一次实际搜索，缓存命中不应改写快照编号。建议先在脚本层用 `MAGNET_CACHE` 隔离会话，不急于内置查询缓存。
- [x] 评估集中注册内置搜索源，减少新增源时对 [Kind、默认配置和请求分发](src/providers/mod.rs) 的重复修改。
  - 实现：默认配置收敛至 `BUILTIN_PROVIDERS` 注册表；请求分发仍为一处 `match`（新增协议时才加分支，共用 feeds 协议的源无需改动分发）。

## P2 待接入源

- [ ] 评估并接入 [wuqianox.top](https://wuqianox.top/)
  - 固定测试词：`子子西`
  - 当前状态：主页会跳转或触发验证码，尚未确认稳定的搜索 API、RSS 或可解析页面。
  - 2026-12-18 复查：首页 HTTP 200（jQuery 模板页），`GET /search?keyword=子子西` 仍重定向回首页且无 magnet 结果；页面脚本中未见搜索 API 或验证码调用。结论不变。
  - 接入条件：确认搜索请求可稳定返回真实标题和磁力链接，并补充离线解析测试。

- [ ] 评估并接入 [OpenBT](https://openbt.cc/)
  - 调研日期：2026-10-20；最新地址参考[地址发布页](https://openbtdizhi.com/zh-cn/)。
  - 当前状态：主域名请求触发 Cloudflare HTTP 403；备用域名 `openbtao.cc` 的说明页可访问，但 `GET /zh-cn/search?q=ubuntu` 跳回首页，部分请求返回 HTTP 429。尚未找到公开搜索 API，未验证结果解析、分页或磁力链接提取。
  - 2026-12-18 复查：主域名仍返回 Cloudflare 403 挑战页；`openbtao.cc/zh-cn/search?q=ubuntu` 现返回 403 页面。结论不变，仍无可验证的搜索接口。
  - 后续检查：确认可稳定访问的搜索接口或页面，核实 infohash、标题、大小、磁力链接及分页行为；收录时间不能直接作为发布时间，做种数等未确认字段保留未知。
  - 接入条件：取得真实搜索响应后补充离线解析测试，并验证限流与访问失败处理，再决定是否加入 provider。

## P3 可选扩展

- [ ] 评估搜索历史与会话 ID。现有脚本可先通过 `--cache` 或 `MAGNET_CACHE` 隔离并发会话。
- [ ] 评估 BitTorrent v2 支持，明确纯 v2 和混合种子的标识、去重及磁力链接生成规则，保持现有 BTIH 接口兼容。
