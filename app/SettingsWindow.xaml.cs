using System.Security.Cryptography;
using System.Windows;
using System.Windows.Automation;
using System.Windows.Controls;

namespace TransDesk;

public partial class SettingsWindow : Window
{
    internal Preferences Value { get; private set; }
    private readonly Dictionary<Provider, PasswordBox> keys = [];
    private readonly HashSet<Provider> removed = [];

    internal SettingsWindow(Preferences settings)
    {
        Value = settings;
        InitializeComponent();
        Local.Text = settings.Local.Model;
        Port.Text = settings.Port.ToString();
        OpenAI.Text = settings.OpenAI.Model;
        Google.Text = settings.Google.Model;
        Anthropic.Text = settings.Anthropic.Model;
        foreach (var provider in new[] { Provider.OpenAI, Provider.Google, Provider.Anthropic })
            AddKey(provider);
        Engine.ItemsSource = new[] { "本地模型", "OpenAI", "Google", "Anthropic" };
        Judge.ItemsSource = new[] { "本机规则", "OpenAI", "Google" };
        Engine.SelectedIndex = (int)settings.Engine;
        Judge.SelectedIndex = (int)settings.Judge;
    }

    private void AddKey(Provider provider)
    {
        var box = keys[provider] = new PasswordBox();
        AutomationProperties.SetName(box, provider + " API 密钥");
        var hint = new TextBlock
        {
            Text = Value.Get(provider).ProtectedKey.Length > 0 ? "已加密保存" : "未填写",
            IsHitTestVisible = false, Margin = new Thickness(11, 0, 0, 0),
            VerticalAlignment = VerticalAlignment.Center, Style = (Style)FindResource("Hint")
        };
        box.PasswordChanged += (_, _) => hint.Visibility = box.Password.Length == 0 ? Visibility.Visible : Visibility.Hidden;
        var erase = new Button { Content = "\uE74D", ToolTip = $"删除 {provider} 密钥", Style = (Style)FindResource("Icon") };
        erase.Click += (_, _) =>
        {
            removed.Add(provider);
            box.Clear();
            hint.Text = "保存后移除";
        };
        foreach (var item in new FrameworkElement[] { box, hint, erase })
        {
            Grid.SetRow(item, (int)provider + 1);
            Grid.SetColumn(item, item == erase ? 3 : 2);
            Connections.Children.Add(item);
        }
    }

    private void EngineChanged(object sender, SelectionChangedEventArgs e)
    {
        Judge.IsEnabled = Engine.SelectedIndex != 0;
        if (!Judge.IsEnabled) Judge.SelectedIndex = 0;
        Describe();
    }

    private void JudgeChanged(object sender, SelectionChangedEventArgs e) => Describe();

    private void Describe()
    {
        Disclosure.Text = Engine.SelectedIndex == 0
            ? "仅连接 127.0.0.1 的 OpenAI 兼容接口（/v1/chat/completions）。请先启动 Ollama 或其他本地服务，不会调用云端判断。"
            : $"原文将发送给 {Engine.SelectedItem}，划选时会包含全文。" + (Judge.SelectedIndex > 0
                ? $"自动模式会先将原文发给 {Judge.SelectedItem} 判断词条或整段，可能额外计费。" : "模式由本机判断。");
    }

    private Connection Read(Provider provider, TextBox model)
    {
        var current = Value.Get(provider) with { Model = model.Text.Trim() };
        var key = keys[provider].Password.Trim();
        if (key.Any(c => c < 33 || c > 126))
            throw new TranslationException($"{provider} 密钥包含无效字符。");
        return key.Length > 0 || removed.Contains(provider) ? current.WithKey(key) : current;
    }

    private void Save(object sender, RoutedEventArgs e)
    {
        if (!int.TryParse(Port.Text, out var port) || port is < 1 or > 65535)
        {
            Error.Text = "本地端口范围为 1 到 65535。";
            return;
        }
        try
        {
            var next = Value with
            {
                Engine = (Provider)Engine.SelectedIndex, Judge = (Provider)Judge.SelectedIndex,
                Port = port, Local = new(Local.Text.Trim()),
                OpenAI = Read(Provider.OpenAI, OpenAI), Google = Read(Provider.Google, Google),
                Anthropic = Read(Provider.Anthropic, Anthropic)
            };
            if (!next.Valid) { Error.Text = "请填写有效的模型 ID。"; return; }
            foreach (var provider in new[] { next.Engine, next.Judge })
            {
                if (provider == Provider.Local || next.Get(provider).ProtectedKey.Length > 0) continue;
                Error.Text = $"请填写 {provider} 密钥，或改用其他服务。";
                return;
            }
            Value = next;
            DialogResult = true;
        }
        catch (TranslationException ex) { Error.Text = ex.Message; }
        catch (CryptographicException) { Error.Text = "Windows 无法加密密钥，设置未保存。"; }
    }
}
