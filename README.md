# TransDesk

<img src="src-tauri/icons/128x128.png" width="72" alt="TransDesk">

Windows 桌面翻译工具。复制一段文字，按 `Ctrl+Alt+X` 呼出翻译窗口。可以看整段译文、查单词的多个义项，或选中一句话里的短语，查看它在上下文中的含义。

复制不了的文字，按 `Ctrl+Alt+Shift+X` 在屏幕上框出来，译文就直接出来。只想要文字，框的时候按住 `Shift`，文字就进了剪贴板。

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

1. 选择 OpenAI、Google、Anthropic、Ollama 或 OpenAI 兼容服务。本机开着 Ollama 时，第一次运行会自动填好已经装好的模型。其他预填的模型名需要按自己的服务核对。
2. 用一段不含私人信息的文字试译。按 `Enter` 翻译，`Shift+Enter` 换行。选中原文里的一小段可以查看解释。
3. 关闭窗口后程序仍在托盘里运行。完全退出请用托盘菜单。

**使用快捷键前请注意剪贴板内容。** 默认呼出会带入剪贴板并直接翻译，可能把文字发往所选服务。截图后也默认直接翻译。设置里的“自动翻译”给呼出、截图、粘贴和划选解释各留了一个开关，后两个默认关闭。关着的只填进原文框，按 `Enter` 才发送。可选的云端决策模型也会接收需要判断的文字，即使翻译服务选的是本地模型。

设置保存在本机。手动保存的密钥由 Windows 凭据管理器保管。使用包含 `base_url` 和 `api_key` 的连接文件时，请把文件放在仓库外。反馈问题时请使用虚构内容。

## 截图和图片

截图、图片和复制的文字走同一条路，认出来的字直接填进原文框。

| 怎么放进来 | 结果 |
|---|---|
| 按 `Ctrl+Alt+Shift+X`，在屏幕上框一块 | 弹出窗口并翻译 |
| 框的时候按住 `Shift` | 只把文字放进剪贴板，不打开窗口 |
| 用别的工具截图后，按 `Ctrl+Alt+X` 呼出 | 认出剪贴板里的图并翻译 |
| 把图片粘贴、拖进窗口，或点“打开图片” | 填进原文框，默认按 `Enter` 才翻译 |

原文框上方会留一条小图，点开可以对照。横着的图可以转 90 度再认，也可以把接成段落的文字切回图上的换行。

- 图片在本机识别，不上传。发给模型的只有认出来的文字。
- 能认简体和繁体中文、英文、日文，以及法、德、西等欧洲的拉丁字母文字。韩文、俄文、越南文还认不了。
- 并排的两栏会分开读，表格的各列用制表符隔开。
- 一次认一张。手写字没有专门测过。

浏览器 Demo 里没有这项功能。

## 使用 Ollama

接口类型选“Ollama”，地址默认是 `http://127.0.0.1:11434`。思考强度会换成所选模型支持的档位。上下文按原文长短自动定，也可以自己指定。

以前用兼容接口连 Ollama 的，可以在设置里点“改用 Ollama 接口”。兼容接口设不了上下文长度，默认常常只有 4096，几千字的原文会译到一半就断。

## 开发与许可

[开发说明](DEVELOPMENT.md)包含测试命令、已验证范围和产品决定。当前不含文档翻译。源码采用 [MIT 许可证](LICENSE)。识字用的 PP-OCRv6 模型来自 PaddleOCR，采用 [Apache 2.0 许可证](src-tauri/resources/ocr/LICENSE)。