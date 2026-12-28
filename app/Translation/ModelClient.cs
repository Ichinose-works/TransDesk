using System.Net;
using System.Net.Http.Headers;
using System.Net.Http.Json;
using System.Text.Json;

namespace TransDesk;

internal sealed class ModelClient : IDisposable
{
    // Separate handlers ensure even a system-wide HTTP proxy cannot receive local prompts.
    private readonly HttpClient cloud;
    private readonly HttpClient local;

    public ModelClient(HttpMessageHandler? testHandler = null)
    {
        cloud = Client(testHandler ?? new HttpClientHandler { AllowAutoRedirect = false, UseCookies = false });
        local = Client(testHandler ?? new HttpClientHandler { AllowAutoRedirect = false, UseCookies = false, UseProxy = false });
    }

    private static HttpClient Client(HttpMessageHandler handler) => new(handler)
    {
        Timeout = TimeSpan.FromSeconds(90), MaxResponseContentBufferSize = 2 * 1024 * 1024
    };

    public async Task<string> Generate(Provider provider, Preferences settings, string instruction,
        string data, CancellationToken token, bool dictionary = false)
    {
        try
        {
            using var request = Create(provider, settings, instruction, data, dictionary);
            var client = provider == Provider.Local ? local : cloud;
            using var response = await client.SendAsync(request, token);
            if (!response.IsSuccessStatusCode)
            {
                throw new TranslationException(response.StatusCode switch
                {
                    HttpStatusCode.Unauthorized or HttpStatusCode.Forbidden => $"请检查 {provider} 的密钥和权限。",
                    HttpStatusCode.TooManyRequests => $"{provider} 请求过多或额度不足，请稍后重试。",
                    HttpStatusCode.NotFound or HttpStatusCode.BadRequest => "请检查模型名称、接口和输入长度。",
                    _ => $"模型请求失败（HTTP {(int)response.StatusCode}）。"
                });
            }
            using var document = JsonDocument.Parse(await response.Content.ReadAsStreamAsync(token));
            var root = document.RootElement;
            var answer = provider switch
            {
                Provider.Google => GoogleText(root.GetProperty("candidates")[0]),
                Provider.Anthropic => ClaudeText(root),
                _ => ChatText(root.GetProperty("choices")[0])
            };
            if (string.IsNullOrWhiteSpace(answer))
                throw new TranslationException("模型没有返回文本，请调整内容或更换模型。");
            return answer.Trim();
        }
        catch (OperationCanceledException) when (!token.IsCancellationRequested)
        {
            throw new TranslationException("请求超时，请重试或更换模型。");
        }
        catch (HttpRequestException)
        {
            throw new TranslationException(provider == Provider.Local
                ? $"无法连接本地服务，请检查端口 {settings.Port} 和已加载的模型。"
                : $"无法连接 {provider}，请检查网络。");
        }
        catch (Exception e) when (e is JsonException or InvalidOperationException or
            KeyNotFoundException or IndexOutOfRangeException or FormatException)
        {
            throw new TranslationException("无法读取模型回复，请检查模型、密钥或接口兼容性。");
        }
    }

    private static readonly JsonElement EntryFormat = JsonSerializer.Deserialize<JsonElement>("""
        {"type":"json_schema","json_schema":{"name":"entry","strict":true,"schema":{
          "type":"object","additionalProperties":false,"required":["phonetic","senses"],
          "properties":{"phonetic":{"type":"string"},"senses":{"type":"array","items":{
            "type":"object","additionalProperties":false,"required":["part","meaning","example","translation"],
            "properties":{"part":{"type":"string"},"meaning":{"type":"string"},
                          "example":{"type":"string"},"translation":{"type":"string"}}
          }}}
        }}}
        """);

    private static HttpRequestMessage Create(Provider provider, Preferences settings, string instruction, string data,
        bool dictionary)
    {
        var connection = settings.Get(provider);
        var model = connection.Model;
        var key = provider == Provider.Local ? "" : connection.GetKey();
        if (provider != Provider.Local && (string.IsNullOrWhiteSpace(key) || key.Any(c => c < 33 || c > 126)))
            throw new TranslationException($"请先在设置中填写有效的 {provider} 密钥。");
        var request = new HttpRequestMessage { Method = HttpMethod.Post };
        if (provider == Provider.Google)
        {
            request.RequestUri = new($"https://generativelanguage.googleapis.com/v1beta/models/{Uri.EscapeDataString(model)}:generateContent");
            request.Headers.Add("x-goog-api-key", key);
            request.Content = JsonContent.Create(new
            {
                systemInstruction = new { parts = new[] { new { text = instruction } } },
                contents = new[] { new { role = "user", parts = new[] { new { text = data } } } }
            });
        }
        else if (provider == Provider.Anthropic)
        {
            request.RequestUri = new("https://api.anthropic.com/v1/messages");
            request.Headers.Add("x-api-key", key);
            request.Headers.Add("anthropic-version", "2023-06-01");
            request.Content = JsonContent.Create(new
            {
                model, max_tokens = 8192, system = instruction,
                messages = new[] { new { role = "user", content = data } }
            });
        }
        else
        {
            request.RequestUri = provider == Provider.Local
                ? new($"http://127.0.0.1:{settings.Port}/v1/chat/completions")
                : new("https://api.openai.com/v1/chat/completions");
            // Qwen3's default reasoning can take longer than the translation itself on CPU.
            var qwen = provider == Provider.Local && model.StartsWith("qwen3:", StringComparison.OrdinalIgnoreCase);
            if (qwen) instruction += " /no_think";
            if (provider == Provider.OpenAI) request.Headers.Authorization = new AuthenticationHeaderValue("Bearer", key);
            var body = new Dictionary<string, object>
            {
                ["model"] = model, ["messages"] = new[]
                {
                    new { role = "system", content = instruction }, new { role = "user", content = data }
                }
            };
            if (dictionary && (provider == Provider.OpenAI || qwen)) body["response_format"] = EntryFormat;
            request.Content = JsonContent.Create(body);
        }
        return request;
    }

    private static string? GoogleText(JsonElement candidate)
    {
        CheckFinish(candidate, "finishReason", "STOP");
        return string.Concat(candidate.GetProperty("content").GetProperty("parts").EnumerateArray()
            .Where(p => !p.TryGetProperty("thought", out var t) || t.ValueKind != JsonValueKind.True)
            .Select(p => p.TryGetProperty("text", out var text) ? text.GetString() : null));
    }

    private static string? ClaudeText(JsonElement root)
    {
        CheckFinish(root, "stop_reason", "end_turn", "stop_sequence");
        return string.Concat(root.GetProperty("content").EnumerateArray()
            .Where(p => p.GetProperty("type").GetString() == "text").Select(p => p.GetProperty("text").GetString()));
    }

    private static string? ChatText(JsonElement choice)
    {
        CheckFinish(choice, "finish_reason", "stop");
        return choice.GetProperty("message").GetProperty("content").GetString();
    }

    private static void CheckFinish(JsonElement item, string key, params string[] success)
    {
        if (item.TryGetProperty(key, out var reason) && !success.Contains(reason.GetString()))
            throw new TranslationException("模型未完整作答，请缩短或调整原文后重试。");
    }

    public void Dispose()
    {
        cloud.Dispose();
        local.Dispose();
    }
}
