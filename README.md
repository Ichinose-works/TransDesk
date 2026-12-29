# TransDesk

<img src="src-tauri/icons/128x128.png" width="72" alt="TransDesk">

Windows 桌面翻译工具。复制一段文字，按 `Ctrl+Alt+X` 呼出翻译窗口。可以看整段译文、查单词的多个义项，或选中一句话里的短语，查看它在上下文中的含义。

目前提供 0.1.0 开发版源码。界面使用 React 和 TypeScript，桌面端使用 Tauri 2 和 Rust。

## 先用示例试一遍

准备 Git、Node.js 26 和 npm。在 PowerShell 中执行以下命令。

```powershell
git clone https://github.com/Ichinose-works/TransDesk.git
Set-Location TransDesk
npm ci
npm run dev
```

打开 [本机 Demo](http://127.0.0.1:1431/)。用顶部控制条模拟一次呼出，看看 “table the proposal” 在例句里是什么意思。切换左右或上下布局，在原文中选取高亮的短语。Demo 使用写好的样例，无需密钥，不读系统剪贴板。

## 连接自己的模型

桌面开发还需要 Rust 的 MSVC 工具链、Visual Studio C++ 生成工具和 WebView2。准备好 [Tauri 的 Windows 依赖](https://v2.tauri.app/start/prerequisites/#windows)后运行 `npm run desktop:dev`，从托盘打开设置。

1. 选择 OpenAI、Google、Anthropic 或 OpenAI 兼容服务。使用本地模型时填写兼容接口地址。型号在窗口上方的“模型”里选，列表从服务读取，也可以直接输入 ID。预填的型号需要按自己的服务核对。
2. 用一段不含私人信息的文字试译。按 `Enter` 翻译，`Shift+Enter` 换行。选中原文里的一小段可以查看解释。
3. 关闭窗口后程序仍在托盘里运行。完全退出请用托盘菜单。

**使用快捷键前请注意剪贴板内容。** 默认呼出会带入剪贴板并尝试直接翻译，可能把文字发往所选服务。普通粘贴后自动翻译是另一个开关，默认关闭。可选的云端决策模型也会接收需要判断的文字，即使翻译服务选的是本地模型。

设置保存在本机。手动保存的密钥由 Windows 凭据管理器保管。使用包含 `base_url` 和 `api_key` 的连接文件时，请把文件放在仓库外。反馈问题时请使用虚构内容。

## 开发与许可

[开发说明](DEVELOPMENT.md)包含测试命令、已验证范围和产品决定。当前不含截图识别或文档翻译。源码采用 [MIT 许可证](LICENSE)。