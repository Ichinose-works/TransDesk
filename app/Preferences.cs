using System.Security.Cryptography;
using System.Text;
using System.Text.Json;

namespace TransDesk;

internal enum Provider { Local, OpenAI, Google, Anthropic }
internal enum Mode { Auto, Entry, Passage }

internal sealed record Connection(string Model, string ProtectedKey = "")
{
    public Connection WithKey(string key)
    {
        var bytes = Encoding.UTF8.GetBytes(key);
        try
        {
            return this with
            {
                ProtectedKey = key.Length == 0 ? "" : Convert.ToBase64String(
                    ProtectedData.Protect(bytes, null, DataProtectionScope.CurrentUser))
            };
        }
        finally { CryptographicOperations.ZeroMemory(bytes); }
    }

    public string GetKey()
    {
        if (string.IsNullOrEmpty(ProtectedKey)) return "";
        try
        {
            var bytes = ProtectedData.Unprotect(Convert.FromBase64String(ProtectedKey), null,
                DataProtectionScope.CurrentUser);
            try { return Encoding.UTF8.GetString(bytes); }
            finally { CryptographicOperations.ZeroMemory(bytes); }
        }
        catch (Exception e) when (e is CryptographicException or FormatException)
        {
            throw new TranslationException("密钥无法解密，请在设置中重新填写。");
        }
    }
}

internal sealed record Preferences
{
    public Provider Engine { get; init; }
    public Provider Judge { get; init; }
    public Connection Local { get; init; } = new("qwen3:4b");
    public Connection OpenAI { get; init; } = new("gpt-4.1-mini");
    public Connection Google { get; init; } = new("gemini-3.1-flash-lite");
    public Connection Anthropic { get; init; } = new("claude-haiku-4-5");
    public int Port { get; init; } = 11434;
    public bool Stacked { get; init; }
    public bool AutoPaste { get; init; }
    public bool AutoSelection { get; init; }
    public string Source { get; init; } = "自动检测";
    public string Target { get; init; } = "简体中文";

    public static readonly string[] Languages =
    [
        "简体中文", "英语", "繁體中文", "日语", "韩语", "法语", "德语", "西班牙语",
        "葡萄牙语", "意大利语", "俄语", "阿拉伯语", "泰语", "越南语", "印尼语", "荷兰语"
    ];

    public Connection Get(Provider provider) => provider switch
    {
        Provider.OpenAI => OpenAI,
        Provider.Google => Google,
        Provider.Anthropic => Anthropic,
        _ => Local
    };

    public bool Valid => Enum.IsDefined(Engine) && Judge is Provider.Local or Provider.OpenAI or Provider.Google
        && (Engine != Provider.Local || Judge == Provider.Local)
        && Port is > 0 and <= 65535 && (Source == "自动检测" || Languages.Contains(Source))
        && Languages.Contains(Target) && Enum.GetValues<Provider>().All(p =>
            Get(p) is { Model: { Length: > 0 and <= 120 }, ProtectedKey: not null });
}

internal sealed class PreferenceStore(string directory)
{
    private readonly string path = Path.Combine(directory, "settings.json");

    public Preferences Load(out string warning)
    {
        warning = "";
        try
        {
            if (!File.Exists(path)) return new();
            var settings = JsonSerializer.Deserialize<Preferences>(File.ReadAllBytes(path));
            if (settings is { Valid: true }) return settings;
        }
        catch (Exception e) when (e is IOException or UnauthorizedAccessException or JsonException) { }
        warning = "设置读取失败，已使用本机默认值。";
        return new();
    }

    public bool Save(Preferences settings)
    {
        try
        {
            Directory.CreateDirectory(directory);
            File.WriteAllBytes(path + ".tmp", JsonSerializer.SerializeToUtf8Bytes(settings));
            File.Move(path + ".tmp", path, true);
            return true;
        }
        catch (Exception e) when (e is IOException or UnauthorizedAccessException)
        {
            return false;
        }
    }
}
