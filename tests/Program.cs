using System.Net;
using System.Text.Json;
using System.Windows;
using System.Windows.Controls;
using System.Windows.Media;
using System.Windows.Media.Imaging;
using System.Windows.Threading;

namespace TransDesk.Tests;

internal static class Program
{
    private const string EntryJson = """
        {"phonetic":"/teɪk ɔːf/","senses":[
        {"part":"短语动词","meaning":"（飞机等）起飞","example":"The plane took off at sunrise.","translation":"飞机在日出时起飞。"},
        {"part":"短语动词","meaning":"迅速走红，开始取得成功","example":"Her little café really took off.","translation":"她的小咖啡馆一下子火了。"},
        {"part":"短语动词","meaning":"脱下（衣物）","example":"Please take off your coat.","translation":"请把外套脱下来。"}]}
        """;
    private static int passed;

    private static void Check(bool success, string name)
    {
        if (!success) throw new InvalidOperationException(name);
        Console.WriteLine($"PASS  {name}");
        passed++;
    }

    [STAThread]
    private static int Main(string[] args)
    {
        var directory = Directory.CreateTempSubdirectory("TransDesk-tests-");
        try
        {
            var store = new PreferenceStore(directory.FullName);
            CheckStorage(store, directory.FullName);
            CheckTranslation().GetAwaiter().GetResult();
            CheckProviders().GetAwaiter().GetResult();
            var app = new TestApplication();
            app.InitializeComponent();
            app.Startup += async (_, _) =>
            {
                try
                {
                    await CheckWindow(store, args.FirstOrDefault());
                    app.Shutdown(0);
                }
                catch (Exception e)
                {
                    Console.Error.WriteLine(e);
                    app.Shutdown(1);
                }
            };
            var code = app.Run();
            Console.WriteLine($"{passed} checks passed");
            return code;
        }
        finally { directory.Delete(true); }
    }

    // Tests never start the production tray, register a hotkey or construct SystemClipboard.
    private sealed class TestApplication : Application
    {
        public void InitializeComponent()
        {
            ShutdownMode = ShutdownMode.OnExplicitShutdown;
            var theme = new ResourceDictionary { Source = new Uri("/TransDesk;component/Theme.xaml", UriKind.Relative) };
            Resources.MergedDictionaries.Add(theme);
        }
    }

    private static void CheckStorage(PreferenceStore store, string directory)
    {
        var settings = store.Load(out _);
        Check(!settings.AutoPaste && !settings.AutoSelection && settings.Engine == Provider.Local &&
              settings.Judge == Provider.Local, "private defaults");
        settings = settings with { OpenAI = settings.OpenAI.WithKey("fictional-test-token") };
        Check(store.Save(settings) && !File.ReadAllText(Path.Combine(directory, "settings.json")).Contains("fictional-test-token")
            && store.Load(out _).OpenAI.GetKey() == "fictional-test-token", "DPAPI round trip without plaintext");
        File.WriteAllText(Path.Combine(directory, "settings.json"), """{"Local":null}""");
        Check(store.Load(out var warning) == new Preferences() && warning != "", "invalid preferences revert to local defaults");
        store.Save(new());
    }

    private static async Task CheckTranslation()
    {
        var calls = new List<(Provider Provider, string Data)>();
        var judge = "PASSAGE";
        var translator = new Translator((p, _, _, data, _, dictionary) =>
        {
            calls.Add((p, data));
            if (p == Provider.Google && judge == "error") throw new TranslationException("offline");
            return Task.FromResult(p == Provider.Google ? judge :
                dictionary ? EntryJson : "一段译文");
        });
        var local = new Preferences();
        var cloud = new Preferences { Engine = Provider.Anthropic, Judge = Provider.Google };
        var result = await translator.Run(new("take off", Mode.Auto), local, default);
        Check(result.Senses?.Length == 3 && result.CopyText.Contains("3.") && calls.Count == 1, "auto phrase with all senses");
        Check(new Query("这是很长的一段文字。", Mode.Auto).Guess() == Mode.Passage &&
            new Query("First line\nNext", Mode.Auto).Guess() == Mode.Passage, "CJK and multiline passages");
        calls.Clear();
        result = await translator.Run(new("Take off", Mode.Auto), cloud, default);
        Check(result.Title == "译文" && calls.Select(c => c.Provider).SequenceEqual([Provider.Google, Provider.Anthropic]),
            "explicit cloud classifier precedes engine");
        judge = "error";
        result = await translator.Run(new("take off", Mode.Auto), cloud, default);
        Check(result.Senses?.Length == 3, "judge failure falls back locally");
        calls.Clear();
        result = await translator.Run(new("Go!", Mode.Entry), cloud, default);
        Check(result.Senses != null && calls.Single().Provider == Provider.Anthropic, "manual override skips judge");
        calls.Clear();
        result = await translator.Run(new("bank 河畔 bank", Mode.Passage, 8, 4), cloud, default);
        using var data = JsonDocument.Parse(calls.Single().Data);
        Check(result.Title == "语境释义" && data.RootElement.GetProperty("before").GetString() == "bank 河畔 " &&
              data.RootElement.GetProperty("selected").GetString() == "bank", "exact occurrence and Unicode context");
        Check(Result.Entry("a", "[bad]").Text == "[bad]", "nonconforming local reply remains readable");
        using var cancel = new CancellationTokenSource();
        var staged = new Translator((provider, _, _, _, _, _) =>
        {
            Check(provider == Provider.Google, "cancelled judge prevents second request");
            cancel.Cancel();
            return Task.FromResult("ENTRY");
        });
        try { await staged.Run(new("short", Mode.Auto), cloud, cancel.Token); throw new Exception("not cancelled"); }
        catch (OperationCanceledException) when (cancel.IsCancellationRequested) { }
    }

    private sealed class FakeHandler : HttpMessageHandler
    {
        public Func<HttpRequestMessage, string, HttpResponseMessage> Respond = null!;
        protected override async Task<HttpResponseMessage> SendAsync(HttpRequestMessage request, CancellationToken token)
            => Respond(request, await request.Content!.ReadAsStringAsync(token));
    }

    private static async Task CheckProviders()
    {
        var settings = new Preferences
        {
            OpenAI = new Connection("model-a").WithKey("fake-a"),
            Google = new Connection("model-b").WithKey("fake-b"),
            Anthropic = new Connection("model-c").WithKey("fake-c")
        };
        var handler = new FakeHandler();
        using var client = new ModelClient(handler);
        foreach (var provider in Enum.GetValues<Provider>())
        {
            handler.Respond = (message, body) =>
            {
                Check(message.Method == HttpMethod.Post && !body.Contains("fake-") && body.Contains("example") &&
                      !message.RequestUri!.Query.Contains("fake-") && provider switch
                {
                    Provider.Local => message.RequestUri.AbsoluteUri == "http://127.0.0.1:11434/v1/chat/completions" &&
                        !message.Headers.Any(h => h.Key.Contains("key") || h.Key == "Authorization"),
                    Provider.OpenAI => message.RequestUri.Host == "api.openai.com" && message.Headers.Authorization?.Parameter == "fake-a",
                    Provider.Google => message.RequestUri.Host == "generativelanguage.googleapis.com" &&
                        message.Headers.GetValues("x-goog-api-key").Single() == "fake-b" && body.Contains("systemInstruction"),
                    _ => message.RequestUri.Host == "api.anthropic.com" && message.Headers.GetValues("x-api-key").Single() == "fake-c"
                        && body.Contains("max_tokens")
                }, $"{provider} destination, authentication and body");
                return new(HttpStatusCode.OK)
                {
                    Content = new StringContent(provider switch
                    {
                        Provider.Google => """{"candidates":[{"content":{"parts":[{"thought":true,"text":"hidden"},{"text":"ok"}]}}]}""",
                        Provider.Anthropic => """{"content":[{"type":"thinking"},{"type":"text","text":"ok"}]}""",
                        _ => """{"choices":[{"message":{"content":"ok"}}]}"""
                    })
                };
            };
            Check(await client.Generate(provider, settings, "translate", "example", default) == "ok", $"{provider} response");
        }
        handler.Respond = (_, _) => new(HttpStatusCode.BadRequest) { Content = new StringContent("confidential input") };
        try { await client.Generate(Provider.Google, settings, "translate", "text", default); throw new Exception("expected error"); }
        catch (TranslationException e) { Check(!e.Message.Contains("confidential"), "do not expose server errors"); }
    }

    private sealed class FictionalClipboard : IClipboard
    {
        public int Reads;
        public string Text = "take off";
        public string Read() { Reads++; return Text; }
        public void Write(string text) => Text = text;
    }

    private static void Click(Button button) => button.RaiseEvent(new RoutedEventArgs(Button.ClickEvent));

    private static async Task CheckWindow(PreferenceStore store, string? capture)
    {
        var clipboard = new FictionalClipboard();
        var calls = 0;
        var late = new TaskCompletionSource<string>();
        var translator = new Translator((_, _, _, data, _, dictionary) =>
        {
            calls++;
            if (data.Contains("delay")) return late.Task;
            return Task.FromResult(dictionary ? EntryJson : data.Contains("selected")
                ? "在这里，take off 表示“开始走红”。前文说的是一家新咖啡馆，而作家的到访带来了关注。"
                : "飞机将在日出时起飞。\n\n一位当地作家光顾后，她新开的咖啡馆开始走红。");
        });
        var window = new MainWindow(store, translator, clipboard);
        window.Show();
        await Dispatcher.Yield(DispatcherPriority.ApplicationIdle);
        window.UpdateLayout();
        Check(clipboard.Reads == 0 && calls == 0, "startup does not read clipboard or send text");
        Capture(window, capture, "empty");
        window.InvokeHotkey();
        Check(window.SourceText.Text == "take off" && clipboard.Reads == 1 && calls == 0, "shortcut imports without sending by default");
        Click(window.RunButton);
        Check(window.Definitions.Items.Count == 3, "dictionary rendered");
        Capture(window, capture, "entry");
        Click(window.CopyButton);
        Check(clipboard.Text.Contains("脱下"), "copy all senses");
        Click(window.Sample);
        Click(window.RunButton);
        var text = window.Answer.Text;
        window.SourceText.Select(window.SourceText.Text.LastIndexOf("take off", StringComparison.Ordinal), 8);
        Check(calls == 2 && window.RunCaption.Text == "解释选区", "selecting a word is passive by default");
        Click(window.RunButton);
        Check(window.ResultTitle.Text == "语境释义", "manual selection explanation");
        await Dispatcher.Yield(DispatcherPriority.ApplicationIdle);
        Capture(window, capture, "context");
        Click(window.Back);
        Check(window.Answer.Text == text && calls == 3, "restore previous translation without charging again");
        window.Rows.IsChecked = true;
        Check(Grid.GetRow(window.OutputPanel) == 1 && store.Load(out _).Stacked, "stacked layout saved");
        Capture(window, capture, "stack");
        window.Width = window.MinWidth;
        window.Height = window.MinHeight;
        Capture(window, capture, "small");
        var settings = new SettingsWindow(new()) { Owner = window };
        settings.Show();
        Capture(settings, capture, "settings");
        settings.Close();
        window.SourceText.Text = "delay";
        Click(window.RunButton);
        window.SourceText.Text = "new input";
        late.SetResult("stale");
        await Dispatcher.Yield(DispatcherPriority.ApplicationIdle);
        Check(window.Answer.Text == "" && window.RunCaption.Text == "翻译", "ignore late response after edit");
        window.AutoPaste.IsChecked = true;
        window.AutoPaste.RaiseEvent(new RoutedEventArgs(CheckBox.ClickEvent));
        clipboard.Text = "hello.";
        window.InvokeHotkey();
        Check(calls == 5 && window.Answer.Text == text, "opt-in automatic translation");
        window.SourceText.SelectAll();
        clipboard.Text = "take off";
        Click(window.PasteButton);
        Check(calls == 6 && window.Definitions.Items.Count == 3, "paste replaces selection and runs once");
        window.AutoSelection.IsChecked = true;
        window.AutoSelection.RaiseEvent(new RoutedEventArgs(CheckBox.ClickEvent));
        window.SourceText.Select(0, 4);
        window.SourceText.Select(5, 3);
        await Task.Delay(740);
        Check(calls == 7 && window.SelectedQuote.Text == "off", "auto explanation debounces selection");
        window.Close();
        Check(!window.IsVisible, "close hides the window");
    }

    private static void Capture(Window window, string? directory, string name)
    {
        if (directory == null) return;
        Directory.CreateDirectory(directory);
        window.UpdateLayout();
        var image = new RenderTargetBitmap((int)window.ActualWidth, (int)window.ActualHeight, 96, 96, PixelFormats.Pbgra32);
        image.Render(window);
        var encoder = new PngBitmapEncoder();
        encoder.Frames.Add(BitmapFrame.Create(image));
        using var file = File.Create(Path.Combine(directory, name + ".png"));
        encoder.Save(file);
    }
}
