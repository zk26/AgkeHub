<p align="center">
  <img src="public/app-icon.png" width="100" height="100" alt="AgkeHub">
</p>

<h1 align="center">AgkeHub</h1>

<p align="center">
  <strong>多平台 AI 账号管理中心 · 积分 / 签到 / 余额一站式</strong>
</p>

<p align="center">
  <a href="https://github.com/zk26/AgkeHub/releases"><img src="https://img.shields.io/github/v/release/zk26/AgkeHub?style=flat-square" alt="Version"></a>
  <a href="https://github.com/zk26/AgkeHub/blob/main/LICENSE"><img src="https://img.shields.io/github/license/zk26/AgkeHub?style=flat-square" alt="License"></a>
  <img src="https://img.shields.io/badge/Tauri-2.x-blue?style=flat-square" alt="Tauri">
  <img src="https://img.shields.io/badge/平台-Windows-blue?style=flat-square" alt="Platform">
  <a href="https://gitee.com/ikee002/AgkeHub/releases"><img src="https://img.shields.io/badge/Gitee-镜像-red?style=flat-square" alt="Gitee Mirror"></a>
</p>

<p align="center">
  <img src="docs/screenshots/dashboard.png" width="860" alt="AgkeHub 仪表盘">
</p>

---

## 功能特性

| 功能 | 说明 |
|------|------|
| 🔑 **账号统一管理** | TRAE 个人版 / 企业版、WorkBuddy / CodeBuddy、Qoder 多账号集中管理，支持分组、筛选、搜索与拖拽排序 |
| 📥 **三种登录方式** | 桌面端凭据导入 / 扫码登录 / 手动粘贴 Token，无需开发者级凭证 |
| 💰 **积分余额查询** | 真实平台接口查询，仪表盘分布卡片 + 近 14 天趋势折线图（总和 + 每账号曲线） |
| ✅ **每日自动签到** | 启动补签 + 每 30 分钟轮询；TRAE 多账号设备号派生方案，同一台电脑可签多个号 |
| ⚡ **批量签到** | 每账号可勾选参与，平台不支持自动跳过；官方客户端签完可「确认结果」同步状态 |
| 🧮 **AI 工具余额** | DeepSeek / Kimi / MIMO 等外部 API 余额查询，手动条目记账，支持为每个条目设置头像 |
| 🎛️ **查询频率控制** | 每账号独立配置：月额度模式（用完即停、重置日恢复）、余量为 0 强制查询等策略 |
| 🖥️ **桌面余额小组件** | 原生 Win32 悬浮窗：置顶 / 刷新 / 主窗，账号列表滚动展示，支持自定义背景图、字体颜色、透明度 |
| 💬 **余额气泡与徽章** | 托盘悬浮气泡明细面板 + 任务栏数字徽章，鼠标悬停即可查看全部账号余额 |
| 🎨 **8 套主题** | 外观自定义（背景图、卡片透明度、字体颜色），背景图编辑器所见即所得，侧栏贴纸随主题切换 |
| 🌐 **本地 HTTP API** | 供其他脚本查询余额、推送流水 |
| 🔔 **托盘常驻** | 关闭主窗口最小化到托盘，开机自启可选 |
| 🔍 **智能更新检查** | GitHub / 代理加速 / Gitee 镜像多源并发探测，所选源缺少安装包时自动换源 |

## 界面预览

<table>
  <tr>
    <td width="50%"><img src="docs/screenshots/accounts.png" alt="账号管理"></td>
    <td width="50%"><img src="docs/screenshots/credits.png" alt="积分中心"></td>
  </tr>
  <tr>
    <td align="center">账号管理 · 分组 / 筛选 / 拖拽排序</td>
    <td align="center">积分中心 · 每账号余额快照</td>
  </tr>
  <tr>
    <td><img src="docs/screenshots/checkin.png" alt="签到中心"></td>
    <td><img src="docs/screenshots/tools.png" alt="AI 工具余额"></td>
  </tr>
  <tr>
    <td align="center">签到中心 · 批量签到</td>
    <td align="center">AI 工具余额 · API 查询 / 手动记账</td>
  </tr>
  <tr>
    <td><img src="docs/screenshots/widget.png" alt="桌面余额小组件"></td>
    <td><img src="docs/screenshots/bubble.png" alt="余额气泡"></td>
  </tr>
  <tr>
    <td align="center">桌面余额小组件 · 自定义背景图</td>
    <td align="center">余额气泡 · 明细面板</td>
  </tr>
  <tr>
    <td><img src="docs/screenshots/query-freq.png" alt="查询频率"></td>
    <td><img src="docs/screenshots/settings.png" alt="外观设置"></td>
  </tr>
  <tr>
    <td align="center">查询频率 · 月额度模式</td>
    <td align="center">主题 / 悬浮组件外观自定义</td>
  </tr>
</table>

<p align="center">
  <img src="docs/screenshots/settings-general.png" width="860" alt="通用设置与平台凭证">
</p>
<p align="center"><i>通用设置与平台凭证（凭据仅存于 Windows 凭据管理器）</i></p>

## 安装

前往 [Releases](https://github.com/zk26/AgkeHub/releases) 下载最新 `AgkeHub_x.x.x_x64-setup.exe`：

- GitHub 下载（需能访问 GitHub）：https://github.com/zk26/AgkeHub/releases
- Gitee 镜像（国内直连）：https://gitee.com/ikee002/AgkeHub/releases

安装器为 NSIS 按用户安装（无需管理员权限），安装前会自动结束旧实例。

## 使用说明

1. **添加账号**：账号管理 → 添加账号 → 选择平台 → 扫码登录 / 桌面导入 / 手动粘贴 Token
2. **查看积分**：仪表盘查看分布与趋势；积分中心可手动刷新、查看历史快照，并勾选哪些账号展示到小组件
3. **签到**：签到中心勾选账号 → 批量签到；不支持的平台可在官方客户端签到后「确认结果」
4. **余额查询频率**：积分中心 → 每账号「刷新」旁设置查询模式，月额度账号建议开启「用完即停」
5. **悬浮窗**：设置中开启桌面余额小组件 / 余额气泡，可更换背景图、调整透明度与字体颜色
6. **AI 工具余额**：AI 工具余额页 → 添加条目 → 填入 API Key（DeepSeek / Kimi / MIMO / 自定义），或手动记账

## 安全与隐私

- 凭据仅存于 **Windows 凭据管理器**，数据库不落明文 Token
- API Key 只做只读查询，不产生任何消耗性调用
- 本地 HTTP API 仅绑定 127.0.0.1，端口访问受令牌保护
- 日志自动脱敏，任何接口不采集个人数据

## 开发

```bash
npm install         # 安装前端依赖
npm run tauri dev   # 开发调试
npm run tauri build # 构建安装包
```

技术栈：Tauri 2 + Vue 3 + TypeScript + Rust + SQLite

## 开源协议

本项目基于 [GPL-2.0](LICENSE) 协议开源。
