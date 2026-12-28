using System.Windows;

namespace TransDesk;

public partial class App : Application
{
    private EventWaitHandle? activate;
    private Mutex? instance;
    private RegisteredWaitHandle? listener;
    private Desktop? desktop;
    private ModelClient? client;

    protected override void OnStartup(StartupEventArgs e)
    {
        base.OnStartup(e);
        activate = new(false, EventResetMode.AutoReset, @"Local\TransDesk.Show");
        instance = new(false, @"Local\TransDesk.Instance", out var first);
        if (!first)
        {
            activate.Set();
            Shutdown();
            return;
        }
        var store = new PreferenceStore(Path.Combine(
            Environment.GetFolderPath(Environment.SpecialFolder.LocalApplicationData), "TransDesk"));
        client = new();
        var window = new MainWindow(store, new Translator(client.Generate), new SystemClipboard());
        window.Show();
        desktop = new Desktop(window);
        listener = ThreadPool.RegisterWaitForSingleObject(activate,
            (_, _) => Dispatcher.InvokeAsync(window.Reveal), null, Timeout.Infinite, false);
    }

    protected override void OnExit(ExitEventArgs e)
    {
        listener?.Unregister(null);
        activate?.Dispose();
        desktop?.Dispose();
        client?.Dispose();
        instance?.Dispose();
        base.OnExit(e);
    }
}
