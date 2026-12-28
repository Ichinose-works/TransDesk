using System.ComponentModel;
using System.Runtime.InteropServices;
using System.Windows;
using System.Windows.Controls;
using System.Windows.Input;
using System.Windows.Media;
using System.Windows.Threading;

namespace TransDesk;

public partial class MainWindow : Window
{
    private readonly PreferenceStore store;
    private readonly Translator translator;
    private readonly IClipboard clipboard;
    private readonly DispatcherTimer selectionDelay = new() { Interval = TimeSpan.FromMilliseconds(480) };
    private readonly DispatcherTimer statusDelay = new() { Interval = TimeSpan.FromSeconds(4) };
    private Preferences settings;
    private SettingsWindow? dialog;
    private bool changing = true, hotkeyAvailable = true;
    private CancellationTokenSource? request;
    private Result? original, shown;
    private bool inContext;

    internal MainWindow(PreferenceStore store, Translator translator, IClipboard clipboard)
    {
        this.store = store;
        this.translator = translator;
        this.clipboard = clipboard;
        settings = store.Load(out var warning);
        InitializeComponent();
        Width = Math.Min(Width, SystemParameters.WorkArea.Width);
        Height = Math.Min(Height, SystemParameters.WorkArea.Height);
        From.ItemsSource = new[] { "自动检测" }.Concat(Preferences.Languages);
        To.ItemsSource = Preferences.Languages;
        From.SelectedItem = settings.Source;
        To.SelectedItem = settings.Target;
        AutoPaste.IsChecked = settings.AutoPaste;
        AutoSelection.IsChecked = settings.AutoSelection;
        (settings.Stacked ? Rows : Columns).IsChecked = true;
        changing = false;
        UpdateLayoutChoice();
        Display(null);
        selectionDelay.Tick += (_, _) =>
        {
            if (Mouse.LeftButton == MouseButtonState.Pressed) return;
            selectionDelay.Stop();
            if (HasSelection && IsVisible && settings.AutoSelection) Start();
        };
        Deactivated += (_, _) => selectionDelay.Stop();
        statusDelay.Tick += (_, _) => UpdateStatus();
        UpdateStatus(warning);
        CommandManager.AddPreviewExecutedHandler(SourceText, (_, e) =>
        {
            if (e.Command != ApplicationCommands.Paste) return;
            e.Handled = true;
            Import(false);
        });
        StateChanged += (_, _) =>
        {
            var maximized = WindowState == WindowState.Maximized;
            Frame.Margin = new Thickness(maximized ? SystemParameters.WindowResizeBorderThickness.Left + 4 : 0);
            Zoom.Content = maximized ? "\uE923" : "\uE922";
            Zoom.ToolTip = maximized ? "还原" : "最大化";
        };
        Loaded += (_, _) => SourceText.Focus();
    }

    private Mode CurrentMode => Entry.IsChecked == true ? Mode.Entry :
        Passage.IsChecked == true ? Mode.Passage : Mode.Auto;
    private bool HasSelection => !string.IsNullOrWhiteSpace(SourceText.SelectedText);
    private static Visibility VisibleIf(bool condition) => condition ? Visibility.Visible : Visibility.Collapsed;

    private void RefreshInput()
    {
        var length = SourceText.Text.Length;
        Placeholder.Visibility = Sample.Visibility = VisibleIf(length == 0);
        Counter.Visibility = ClearButton.Visibility = VisibleIf(length != 0);
        Counter.Text = HasSelection ? $"已选 {SourceText.SelectionLength:N0} 字符" : $"{length:N0} 字符";
        RunButton.IsEnabled = !string.IsNullOrWhiteSpace(SourceText.Text);
        RunCaption.Text = request != null ? "停止" : HasSelection ? "解释选区" :
            CurrentMode == Mode.Entry ? "查词" : "翻译";
        RunIcon.Text = request == null ? "\uE72A" : "\uE71A";
    }

    private void UpdateStatus(string message = "")
    {
        statusDelay.Stop();
        var local = settings.Engine == Provider.Local;
        var name = local ? "本地模型" : settings.Engine.ToString();
        ModelName.Text = $"{name}  ·  {settings.Get(settings.Engine).Model}";
        var destination = local ? "仅发送至本机" : $"发送至 {name}";
        if (CurrentMode == Mode.Auto && settings.Judge != Provider.Local)
            destination += $"  ·  {settings.Judge} 判断";
        var shortcut = hotkeyAvailable ? "Ctrl+Alt+X 呼出" : "快捷键被占用，请从托盘打开";
        Status.Text = message.Length > 0 ? message : $"{destination}     ·     {shortcut}";
        Status.ToolTip = Status.Text;
        if (message.Length > 0) statusDelay.Start();
    }

    internal void WarnHotkey()
    {
        hotkeyAvailable = false;
        UpdateStatus();
    }

    private void Display(Result? result, bool context = false, string? error = null)
    {
        shown = result;
        inContext = context;
        var loading = request != null;
        ResultTitle.Text = result?.Title ?? (context ? "语境释义" : CurrentMode == Mode.Entry ? "词条" : "译文");
        SelectedQuote.Text = context ? SourceText.SelectedText.Trim().ReplaceLineEndings(" ") : "";
        Empty.Visibility = VisibleIf(!loading && result == null && error == null);
        Pending.Visibility = VisibleIf(loading);
        PendingLabel.Text = context ? "正在分析语境…" : CurrentMode == Mode.Entry ? "正在整理义项…" : "正在翻译…";
        Failure.Visibility = VisibleIf(error != null);
        ErrorMessage.Text = error;
        CopyButton.Visibility = VisibleIf(result != null);
        Back.Visibility = VisibleIf(context && original != null);
        Answer.Visibility = VisibleIf(result is { Senses: null });
        Answer.Text = result?.Text ?? "";
        Answer.ScrollToHome();
        DictionaryView.Visibility = VisibleIf(result?.Senses != null);
        Word.Text = result?.Senses != null ? result.Text : "";
        Sound.Text = result?.Sound;
        Sound.Visibility = VisibleIf(!string.IsNullOrEmpty(Sound.Text));
        Definitions.ItemsSource = result?.Senses;
        DictionaryView.ScrollToHome();
        RefreshInput();
    }

    private void Cancel()
    {
        selectionDelay.Stop();
        var active = request;
        request = null;
        active?.Cancel();
    }

    private void Reset()
    {
        Cancel();
        original = null;
        Display(null);
    }

    private void Run(object sender, RoutedEventArgs e)
    {
        if (request == null) Start();
        else
        {
            Cancel();
            Display(original);
        }
    }

    private async void Start()
    {
        Cancel();
        if (string.IsNullOrWhiteSpace(SourceText.Text)) return;
        var context = HasSelection;
        var query = new Query(SourceText.Text, CurrentMode, SourceText.SelectionStart,
            context ? SourceText.SelectionLength : 0);
        using var operation = new CancellationTokenSource();
        request = operation;
        Display(null, context);
        try
        {
            var result = await translator.Run(query, settings, operation.Token);
            if (request != operation) return;
            request = null;
            if (!context) original = result;
            Display(result, context);
        }
        catch (OperationCanceledException) when (operation.IsCancellationRequested) { }
        catch (TranslationException e)
        {
            if (request != operation) return;
            request = null;
            Display(null, context, e.Message);
        }
    }

    private void TextChanged(object sender, TextChangedEventArgs e)
    {
        if (!changing) Reset();
    }

    private void SelectionChanged(object sender, RoutedEventArgs e)
    {
        if (changing) return;
        selectionDelay.Stop();
        if (inContext)
        {
            Cancel();
            Display(original);
        }
        RefreshInput();
        if (settings.AutoSelection && HasSelection && SourceText.SelectionLength < SourceText.Text.Length)
            selectionDelay.Start();
    }

    private void Restore(object sender, RoutedEventArgs e)
    {
        Cancel();
        SourceText.Select(SourceText.SelectionStart + SourceText.SelectionLength, 0);
        Display(original);
    }

    private void Clear(object sender, RoutedEventArgs e)
    {
        SourceText.Clear();
        SourceText.Focus();
    }

    private void InsertSample(object sender, RoutedEventArgs e)
    {
        SourceText.Text = "The plane will take off at sunrise.\n\nHer new café began to take off after a local writer visited.";
        SourceText.Focus();
    }

    private void Paste(object sender, RoutedEventArgs e) => Import(false);

    private void Import(bool replace)
    {
        string text;
        try { text = clipboard.Read(); }
        catch (ExternalException) { UpdateStatus("剪贴板正忙，请重试。"); return; }
        if (string.IsNullOrWhiteSpace(text)) { UpdateStatus("剪贴板中没有文本。"); return; }
        if (text.Length > Query.Limit) { UpdateStatus("剪贴板文本超过 20,000 字符，请分段粘贴。"); return; }
        changing = true;
        var at = replace ? 0 : SourceText.SelectionStart;
        if (replace) SourceText.Text = text;
        else SourceText.SelectedText = text;
        SourceText.Select(Math.Min(at + text.Length, SourceText.Text.Length), 0);
        changing = false;
        Reset();
        SourceText.Focus();
        SourceText.ScrollToLine(SourceText.GetLineIndexFromCharacterIndex(SourceText.CaretIndex));
        if (settings.AutoPaste) Start();
    }

    private void Copy(object sender, RoutedEventArgs e)
    {
        if (shown == null) return;
        try { clipboard.Write(shown.CopyText); UpdateStatus("已复制到剪贴板"); }
        catch (ExternalException) { UpdateStatus("无法写入剪贴板，请重试。"); }
    }

    private void ModeChanged(object sender, RoutedEventArgs e)
    {
        if (changing) return;
        SourceText.Select(SourceText.SelectionStart, 0);
        Reset();
        UpdateStatus();
    }

    private void LanguagesChanged(object sender, SelectionChangedEventArgs e)
    {
        if (changing) return;
        ApplyLanguages();
    }

    private void ApplyLanguages()
    {
        Reset();
        Persist(settings with { Source = (string)From.SelectedItem, Target = (string)To.SelectedItem });
    }

    private void Swap(object sender, RoutedEventArgs e)
    {
        var target = settings.Source;
        if (target == "自动检测")
            target = settings.Target is "简体中文" or "繁體中文" ? "英语" : "简体中文";
        changing = true;
        From.SelectedItem = settings.Target;
        To.SelectedItem = target;
        if (shown is { Title: "译文" }) SourceText.Text = shown.Text;
        changing = false;
        ApplyLanguages();
    }

    private void LayoutChanged(object sender, RoutedEventArgs e)
    {
        if (changing) return;
        Persist(settings with { Stacked = Rows.IsChecked == true });
        UpdateLayoutChoice();
    }

    private void UpdateLayoutChoice()
    {
        var vertical = settings.Stacked;
        RightColumn.Width = vertical ? new(0) : new(1, GridUnitType.Star);
        BottomRow.Height = vertical ? new(1.12, GridUnitType.Star) : new(0);
        Grid.SetRow(OutputPanel, vertical ? 1 : 0);
        Grid.SetColumn(OutputPanel, vertical ? 0 : 1);
        InputPanel.Margin = vertical ? new(0, 0, 0, 7) : new(0, 0, 7, 0);
        OutputPanel.Margin = vertical ? new(0, 7, 0, 0) : new(7, 0, 0, 0);
        Illustration.Visibility = VisibleIf(!vertical);
        Grid.SetRow(Actions, vertical ? 0 : 2);
        Actions.Margin = vertical ? new(56, 0, 0, 0) : new(0);
        SourceHeader.Margin = vertical ? new(0, 0, 162, 0) : new(0);
        InputHeader.Height = new(vertical ? 40 : 34);
        InputFooter.Height = new(vertical ? 0 : 40);
        InputPanel.Padding = vertical ? new(20, 10, 20, 4) : new(20, 13, 20, 18);
    }

    private void OptionsChanged(object sender, RoutedEventArgs e)
    {
        selectionDelay.Stop();
        Persist(settings with { AutoPaste = AutoPaste.IsChecked == true, AutoSelection = AutoSelection.IsChecked == true });
    }

    private void Persist(Preferences next)
    {
        settings = next;
        UpdateStatus(store.Save(settings) ? "" : "设置无法保存，本次运行仍有效。");
    }

    private void OpenSettings(object sender, RoutedEventArgs e)
    {
        selectionDelay.Stop();
        dialog = new SettingsWindow(settings) { Owner = this };
        if (dialog.ShowDialog() == true)
        {
            Persist(dialog.Value);
            Reset();
        }
        dialog = null;
    }

    private void OnKey(object sender, KeyEventArgs e)
    {
        if (From.IsDropDownOpen || To.IsDropDownOpen) return;
        if (e.Key == Key.Escape)
        {
            if (request != null) Run(sender, e);
            else if (HasSelection) Restore(sender, e);
            else HideWindow(sender, e);
        }
        else if (Keyboard.Modifiers == ModifierKeys.Control && e.Key == Key.Enter) Run(sender, e);
        else if (Keyboard.Modifiers == ModifierKeys.Control && e.Key == Key.OemComma) OpenSettings(sender, e);
        else return;
        e.Handled = true;
    }

    internal void InvokeHotkey()
    {
        Reveal();
        if (dialog == null) Import(true);
    }

    internal void Reveal()
    {
        if (dialog != null) { dialog.Activate(); return; }
        Show();
        if (WindowState == WindowState.Minimized) WindowState = WindowState.Normal;
        Activate();
        SourceText.Focus();
    }

    private void TogglePin(object sender, RoutedEventArgs e)
    {
        Topmost = !Topmost;
        Pin.Foreground = (Brush)FindResource(Topmost ? "Accent" : "Secondary");
        Pin.Background = Topmost ? (Brush)FindResource("Tint") : Brushes.Transparent;
        Pin.ToolTip = Topmost ? "取消置顶" : "窗口置顶";
    }

    private void Minimize(object sender, RoutedEventArgs e) => WindowState = WindowState.Minimized;
    private void Maximize(object sender, RoutedEventArgs e) =>
        WindowState = WindowState == WindowState.Maximized ? WindowState.Normal : WindowState.Maximized;

    private void HideWindow(object sender, RoutedEventArgs e)
    {
        selectionDelay.Stop();
        Hide();
    }

    private void OnClosing(object? sender, CancelEventArgs e)
    {
        e.Cancel = true;
        HideWindow(this, new RoutedEventArgs());
    }
}
