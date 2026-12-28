# TransDesk

Windows 桌面 AI 翻译器。查一个词时看多个义项和双语例句，读一段话时看完整译文。选中原文里的词句，可以只问它在这里是什么意思。

![TransDesk 词条界面，使用虚构数据](docs/entry.png)

## 开始使用

运行 Windows x64 单文件版 TransDesk.exe，或按下文从源码构建。程序不附带模型。第一次打开时默认使用本地服务，点击标题栏的模型名或按 Ctrl+, 即可配置。

| 选择 | 准备工作 |
| --- | --- |
| 本地模型 | 启动 [Ollama](https://ollama.com/)，运行 `ollama pull qwen3:4b`。也可以使用其他兼容 OpenAI Chat Completions 的本机服务，填写端口和模型 ID。 |
| [OpenAI](https://developers.openai.com/api/docs/models/) | 填写 API 密钥和支持 Chat Completions 的模型 ID。词条模式需要支持 JSON Schema。 |
| [Google](https://ai.google.dev/gemini-api/docs/models) | 使用 Gemini API 密钥和模型 ID，省略 `models/` 前缀。 |
| [Anthropic](https://platform.claude.com/docs/en/models/overview) | 使用 Claude API 密钥和支持 Messages 的模型 ID。 |

选择目标语言，输入文本，按 **Ctrl+Enter**。可以点「试用示例」填入两句包含 *take off* 的原文。尝试选中第二处 *take off*，点击「解释选区」。点「返回全文」即可恢复之前的译文，无需再次请求模型。

- **自动** 根据文本选择词条或整段。短句判断有误时，切换模式后再次执行。设置里可让 OpenAI 或 Google 辅助判断。
- **Ctrl+Alt+X** 唤起窗口，用剪贴板纯文本替换原文。单击系统托盘图标只显示窗口，保留原文。
- **Esc** 依次用于停止请求、退出选区或隐藏窗口。关闭窗口会留在托盘，右键托盘图标可彻底退出。
- 标题栏图钉控制置顶。右上方两枚布局按钮可在左右两栏和上下叠放间切换。

## 数据和费用

- 默认关闭「粘贴即译」和「划选释义」。打开前确认底部显示的发送目标。粘贴即译包括快捷键带入的文本，划选释义会发送**整个原文**及选区位置。没有后台剪贴板监听。
- 本地模式只请求 `http://127.0.0.1:端口/v1/chat/completions`，请确认所用服务及模型也在本地处理。程序不会在本地请求失败时切换到云端。
- 启用云端判断后，自动模式会将原文额外发送给选中的判断服务，可能产生费用。手动模式和选区释义直接走翻译模型。停止本地等待无法撤回已发送的内容。
- 配置位于 `%LOCALAPPDATA%\TransDesk\settings.json`，密钥通过 Windows [DPAPI](https://learn.microsoft.com/dotnet/api/system.security.cryptography.protecteddata) 按当前用户加密。不要分享配置文件。同一用户权限下运行的其他程序仍可能解密。程序不写翻译历史，隐藏到托盘会保留当前窗口内容。
- 模型可能生成不准确的翻译、读音或例句，服务端的数据处理规则和费用由各提供商决定。

## 构建和测试

Windows 上安装 [.NET 10 SDK](https://dotnet.microsoft.com/download/dotnet/10.0)。构建和离线测试不需要 API 密钥。

```powershell
dotnet build TransDesk.slnx -c Release
dotnet run --project tests -c Release --no-build
dotnet run --project app
```

制作自包含的 x64 可执行文件可运行

```powershell
dotnet publish app -c Release -r win-x64 --self-contained true -p:PublishSingleFile=true -p:IncludeNativeLibrariesForSelfExtract=true -p:EnableCompressionInSingleFile=true -p:DebugType=None -o artifacts
```

开发范围和验证约定见 [DEVELOPMENT.md](DEVELOPMENT.md)。项目使用 [MIT 许可](LICENSE)。
