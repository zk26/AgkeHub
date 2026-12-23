# Agkehub AI_TOOLS_BALANCE

> 其他 AI 工具余额管理与记录（独立页面「AI 工具余额」，导航 ◇）。

## 1. 功能形态

| 形态 | 说明 |
| --- | --- |
| API Key 自动查余额 | 内置平台适配，填 Key 自动查询并记录历史 |
| 手动记账模块 | 任意 AI 工具手动建条目，充值 / 消耗 / 调整流水 |
| 本地 HTTP API | 127.0.0.1 REST 接口，供其他工具 / 脚本查询与推送 |

## 2. 内置平台适配（external_provider.rs）

| provider_id | 平台 | 接口 | 币种 |
| --- | --- | --- | --- |
| deepseek | DeepSeek | `GET https://api.deepseek.com/user/balance`（balance_infos[0].total_balance） | CNY |
| moonshot | Moonshot / Kimi | `GET https://api.moonshot.cn/v1/users/me/balance`（data.available_balance，回退 cash+voucher） | CNY |
| siliconflow | 硅基流动 | `GET https://api.siliconflow.cn/v1/user/info`（data.balance） | CNY |
| openai | OpenAI | `GET /v1/dashboard/billing/subscription` + `/usage`（余额 = hard_limit_usd − 当月已用/100） | USD |

- 仅做只读查询，不产生任何消耗性调用。
- API Key 仅存 Windows 凭证管理器（键 `external-key:{entry_id}`），不落库、不入日志。
- 添加条目时立即校验 Key，失败自动回滚不残留。
- 401/403 → `AUTH_EXPIRED` 提示 Key 无效或无权限。

## 3. 数据模型

```
external_entries          条目（kind: api / manual, currency, provider_id, enabled）
external_balance_records  余额快照（source: api_query / manual_edit / transaction）
external_transactions     记账流水（tx_type: recharge / consume / adjust，amount，balance_after）
```

- 记一笔流水会同时追加一条余额快照（source = transaction）。
- 删除条目级联删除其快照与流水。
- 余额汇总：按币种聚合全部条目最新余额；页面同时展示平台账号积分（credits 表 data_status=ok）。

## 4. 本地 HTTP API

- 绑定：`127.0.0.1:{port}`（默认 17888，可在页面修改）
- 鉴权：`Authorization: Bearer {token}`，令牌首次启动自动生成并展示（可复制）
- 端点（前缀 `/api/v1`，全部 JSON）：

| 方法 | 路径 | 说明 |
| --- | --- | --- |
| GET | /ping | 存活检查（免鉴权） |
| GET | /balances | 汇总：platforms（平台账号积分）+ external（AI 工具条目余额） |
| GET | /entries | 条目列表（含最新余额） |
| POST | /entries | 新建手动条目 `{name, currency, initial_balance?, note?}` |
| POST | /entries/{id}/balance | 手动设置余额 `{balance, remark?}` |
| POST | /entries/{id}/transactions | 记流水 `{tx_type: recharge\|consume\|adjust, amount, remark?}`（consume 记为负数，返回 balance_after） |
| GET | /entries/{id}/records | 余额历史（?page=&page_size=） |
| GET | /entries/{id}/transactions | 流水历史（?page=&page_size=） |

- 实现：`api_server.rs`（tiny_http），非阻塞轮询 + shutdown 标志，服务状态在应用重启后不自动恢复（需手动启动）。
- 安全：仅回环地址；未生成令牌时拒绝一切请求；日志不记录请求体。

## 5. 命令清单（commands/external.rs）

- `external_providers` / `external_entry_list`
- `external_entry_add`（含 Key 校验回滚）/ `external_entry_update` / `external_entry_delete`
- `external_manual_set` / `external_key_set`
- `external_query` / `external_query_all`
- `external_transaction_add` / `external_transaction_list` / `external_record_list`
- `api_server_start` / `api_server_stop` / `api_server_status` / `api_server_set_port`
- `external_platform_balances`（平台账号积分只读汇总）

## 6. 扩展新平台

1. 在 `external_provider.rs` 的 `PROVIDERS` 注册平台信息。
2. 在 `query_balance` 增加 match 分支（接口地址、响应解析、币种）。
3. 补充单元测试并更新本文档。
