using System.Runtime.InteropServices;
using System.Windows;
using System.Windows.Interop;
using Forms = System.Windows.Forms;

namespace TransDesk;

internal interface IClipboard
{
    string Read();
    void Write(string text);
}

internal sealed class SystemClipboard : IClipboard
{
    public string Read() => Clipboard.GetText();
    public void Write(string text) => Clipboard.SetText(text);
}

internal sealed class Desktop : IDisposable
{
    private const int HotkeyId = 42, WmHotkey = 0x0312;
    private readonly Forms.NotifyIcon tray;
    private readonly Forms.ContextMenuStrip menu = new();
    private readonly HwndSource source;
    private readonly MainWindow window;
    private readonly bool registered;

    public Desktop(MainWindow window)
    {
        this.window = window;
        source = (HwndSource)PresentationSource.FromVisual(window);
        source.AddHook(Handle);
        registered = RegisterHotKey(source.Handle, HotkeyId, 0x4003, 'X'); // no repeat + Ctrl + Alt
        if (!registered) window.WarnHotkey();
        menu.Items.Add("打开 TransDesk", null, (_, _) => window.Reveal());
        menu.Items.Add("退出", null, (_, _) => Application.Current.Shutdown());
        tray = new Forms.NotifyIcon
        {
            Text = registered ? "TransDesk  ·  Ctrl+Alt+X" : "TransDesk  ·  快捷键不可用",
            Icon = System.Drawing.Icon.ExtractAssociatedIcon(Environment.ProcessPath!),
            ContextMenuStrip = menu,
            Visible = true
        };
        tray.MouseClick += (_, e) => { if (e.Button == Forms.MouseButtons.Left) window.Reveal(); };
    }

    private nint Handle(nint hwnd, int message, nint wParam, nint lParam, ref bool handled)
    {
        if (message == WmHotkey && wParam == HotkeyId && registered)
        {
            handled = true;
            window.InvokeHotkey();
        }
        return 0;
    }

    public void Dispose()
    {
        if (registered) UnregisterHotKey(source.Handle, HotkeyId);
        source.RemoveHook(Handle);
        tray.Visible = false;
        tray.Icon?.Dispose();
        tray.Dispose();
        menu.Dispose();
    }

    [DllImport("user32.dll")]
    private static extern bool RegisterHotKey(nint hwnd, int id, uint modifiers, uint key);
    [DllImport("user32.dll")]
    private static extern bool UnregisterHotKey(nint hwnd, int id);
}
