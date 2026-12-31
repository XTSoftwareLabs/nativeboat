# Launches a built application with an isolated profile, waits, saves a
# window screenshot and the process output, then ends the process. Also
# writes processes.txt: the CPU time of each process the executable runs
# as and of its busiest threads, with its command line.
#
# -Steps drives the window after the wait, by posting messages to its
# focused control or itself, where the keyboard sends them (no global
# input): `wait:SECONDS`, `key:NAME` (Enter, Escape, Tab, F1-F12,
# arrows, a letter or digit...), `chord:ctrl+shift+P` (modifiers are set in
# the application thread's keyboard state while the key is posted),
# `type:TEXT` (key presses, or characters the layout lacks), `move:X,Y`, `click:X,Y`, `rclick:X,Y`,
# `dclick:X,Y`, `tclick:X,Y` (a triple click; clicks take held modifiers
# as a third part, `click:X,Y,ctrl+shift`), `drag:X1,Y1,X2,Y2` (client
# pixels) and `shot:NAME` (saves shot-NAME.png);
# `shotall:NAME` saves every visible window of the process (shot-NAME-N.png).
# `size:WIDTH,HEIGHT` resizes the main window to that client size.
# `style` prints the main window's style and extended style.
# `eval:NAME=EXPRESSION` evaluates script in the page through the DevTools
# protocol of an application started with --remote-debugging-port (CDP_PORT,
# 9333 by default), such as Electron, and saves the value in eval-NAME.txt;
# `eval64:NAME=BASE64` takes the script in base64, for scripts with `;`.
# `dump:NAME` keeps the native page description NATIVEBOAT_DUMP_PAGE writes,
# as it is then, in page-NAME.txt: the page has no engine to evaluate in.
param(
    [Parameter(Mandatory)][string]$Executable,
    [Parameter(Mandatory)][string]$OutputDirectory,
    [double]$WaitSeconds = 8,
    [string[]]$Arguments = @(),
    [string[]]$Steps = @()
)
$ErrorActionPreference = 'Stop'
Add-Type -AssemblyName System.Drawing
Add-Type @'
using System; using System.Runtime.InteropServices; using System.Threading;
public static class Snapshot {
    [DllImport("user32.dll")] static extern bool SetCursorPos(int x, int y);
    [DllImport("user32.dll")] static extern int GetSystemMetrics(int index);

    // Puts the cursor in the screen's bottom right corner, off the window:
    // posted mouse messages leave it where it is, and Windows moves the
    // mouse there over windows that change under it, as an application's
    // child windows do, which would mix moves to it into a drag.
    public static void Park() {
        SetCursorPos(GetSystemMetrics(0) - 1, GetSystemMetrics(1) - 1);
    }

    // Whether mouse steps put the cursor where they post their messages,
    // as a mouse would be: the moves Windows sends where the cursor is,
    // over windows that change under it, then come from that point too.
    public static bool Follow;

    [DllImport("user32.dll")] static extern bool ClientToScreen(IntPtr window, ref POINT point);

    static void Place(IntPtr window, int x, int y) {
        if (!Follow) return;
        var point = new POINT { X = x, Y = y };
        ClientToScreen(window, ref point);
        SetCursorPos(point.X, point.Y);
    }

    delegate bool EnumProc(IntPtr h, IntPtr data);
    [DllImport("user32.dll")] static extern bool EnumWindows(EnumProc proc, IntPtr data);
    [DllImport("user32.dll")] static extern bool IsWindowVisible(IntPtr h);
    [DllImport("user32.dll")] static extern uint GetWindowThreadProcessId(IntPtr h, out uint process);
    // The visible top-level windows of a process.
    public static IntPtr[] Windows(int id) {
        var found = new System.Collections.Generic.List<IntPtr>();
        EnumWindows((h, _) => {
            uint owner;
            GetWindowThreadProcessId(h, out owner);
            if (owner == (uint)id && IsWindowVisible(h)) found.Add(h);
            return true;
        }, IntPtr.Zero);
        return found.ToArray();
    }
    [DllImport("user32.dll")] public static extern bool GetWindowRect(IntPtr h, out RECT r);
    [DllImport("user32.dll")] public static extern bool PrintWindow(IntPtr h, IntPtr dc, uint flags);
    [DllImport("user32.dll")] static extern bool GetClientRect(IntPtr h, out RECT r);
    [DllImport("user32.dll")] public static extern int GetWindowLongW(IntPtr h, int index);
    [DllImport("user32.dll")] static extern bool SetWindowPos(IntPtr h, IntPtr after, int x, int y, int width, int height, uint flags);
    // Resizes the window so that its client area is width x height.
    public static void Size(IntPtr window, int width, int height) {
        RECT outer, inner;
        GetWindowRect(window, out outer);
        GetClientRect(window, out inner);
        int frameWidth = (outer.Right - outer.Left) - (inner.Right - inner.Left);
        int frameHeight = (outer.Bottom - outer.Top) - (inner.Bottom - inner.Top);
        // SWP_NOMOVE | SWP_NOZORDER | SWP_NOACTIVATE
        SetWindowPos(window, IntPtr.Zero, 0, 0, width + frameWidth, height + frameHeight, 0x0002 | 0x0004 | 0x0010);
    }
    [DllImport("user32.dll", EntryPoint = "PostMessageW")] static extern bool PostMessage(IntPtr h, uint message, IntPtr w, IntPtr l);
    [DllImport("user32.dll", EntryPoint = "SendMessageTimeoutW")] static extern IntPtr SendMessageTimeout(IntPtr h, uint message, IntPtr w, IntPtr l, uint flags, uint timeout, out IntPtr result);
    [DllImport("user32.dll")] static extern uint MapVirtualKeyW(uint code, uint type);
    [DllImport("user32.dll")] static extern uint GetWindowThreadProcessId(IntPtr h, IntPtr process);
    [DllImport("kernel32.dll")] static extern uint GetCurrentThreadId();
    [DllImport("user32.dll")] static extern bool AttachThreadInput(uint from, uint to, bool attach);
    [DllImport("user32.dll")] static extern bool GetKeyboardState(byte[] state);
    [DllImport("user32.dll")] static extern bool SetKeyboardState(byte[] state);
    [DllImport("user32.dll")] static extern bool GetGUIThreadInfo(uint thread, ref GUITHREADINFO info);
    public struct RECT { public int Left, Top, Right, Bottom; }
    [DllImport("kernel32.dll")] static extern IntPtr OpenProcess(uint access, bool inherit, int id);
    [DllImport("kernel32.dll")] static extern bool CloseHandle(IntPtr h);
    [DllImport("kernel32.dll")] static extern IntPtr VirtualQueryEx(IntPtr process, IntPtr address, out MEMORY_BASIC_INFORMATION info, IntPtr length);
    [StructLayout(LayoutKind.Sequential)] struct MEMORY_BASIC_INFORMATION {
        public IntPtr BaseAddress, AllocationBase; public uint AllocationProtect; public ushort PartitionId;
        public IntPtr RegionSize; public uint State, Protect, Type;
    }

    [DllImport("kernel32.dll", EntryPoint = "K32QueryWorkingSetEx")] static extern bool QueryWorkingSetEx(IntPtr process, [In, Out] IntPtr[] info, int size);

    // A process's committed memory by kind, in MB: private (heaps, stacks),
    // image pages it may write (data sections, copied on write), other
    // image pages, and mapped files; with, for each, the pages resident and
    // not shared with other processes, which Task Manager counts.
    public static string Regions(int id) {
        IntPtr process = OpenProcess(0x0410, false, id);
        if (process == IntPtr.Zero) return "regions unavailable";
        var committed = new long[4]; var resident = new long[4];
        var large = new System.Collections.Generic.List<long>();
        var pages = new System.Collections.Generic.List<long>(); var kinds = new System.Collections.Generic.List<byte>();
        IntPtr address = IntPtr.Zero; MEMORY_BASIC_INFORMATION info;
        while (VirtualQueryEx(process, address, out info, (IntPtr)Marshal.SizeOf(typeof(MEMORY_BASIC_INFORMATION))) != IntPtr.Zero) {
            long size = info.RegionSize.ToInt64();
            if (info.State == 0x1000) {
                bool writable = (info.Protect & 0xCC) != 0;
                int kind = info.Type == 0x20000 ? 0 : info.Type == 0x1000000 ? (writable ? 1 : 2) : 3;
                committed[kind] += size;
                if (kind == 0) large.Add(size);
                for (long page = 0; page < size; page += 4096) { pages.Add(info.BaseAddress.ToInt64() + page); kinds.Add((byte)kind); }
            }
            long next = info.BaseAddress.ToInt64() + size;
            if (next <= address.ToInt64()) break;
            address = (IntPtr)next;
        }
        // Each entry is the page's address, then its attributes: bit 0
        // valid (resident), bit 15 shared.
        const int batch = 65536;
        var entries = new IntPtr[2 * batch];
        for (int first = 0; first < pages.Count; first += batch) {
            int n = Math.Min(batch, pages.Count - first);
            for (int i = 0; i < n; i++) { entries[2 * i] = (IntPtr)pages[first + i]; entries[2 * i + 1] = IntPtr.Zero; }
            if (!QueryWorkingSetEx(process, entries, n * 2 * IntPtr.Size)) continue;
            for (int i = 0; i < n; i++) {
                long attributes = entries[2 * i + 1].ToInt64();
                if ((attributes & 1) != 0 && (attributes & 0x8000) == 0) resident[kinds[first + i]] += 4096;
            }
        }
        CloseHandle(process);
        large.Sort(); large.Reverse();
        var top = string.Join(" ", large.GetRange(0, Math.Min(5, large.Count)).ConvertAll(x => (x / 1048576.0).ToString("0.0")));
        return string.Format("committed (private resident) MB: private {0} ({1}; largest {2}), image writable {3} ({4}), image other {5} ({6}), mapped {7} ({8})",
            committed[0] / 1048576, resident[0] / 1048576, top, committed[1] / 1048576, resident[1] / 1048576,
            committed[2] / 1048576, resident[2] / 1048576, committed[3] / 1048576, resident[3] / 1048576);
    }
    [StructLayout(LayoutKind.Sequential)] struct GUITHREADINFO {
        public int Size, Flags;
        public IntPtr Active, Focus, Capture, MenuOwner, MoveSize, Caret;
        public RECT CaretRect;
    }

    // Where the keyboard sends input: the application thread's focused
    // window (a native control the page focused), else the window.
    public static IntPtr Focused(IntPtr window) {
        var info = new GUITHREADINFO();
        info.Size = Marshal.SizeOf(info);
        uint thread = GetWindowThreadProcessId(window, IntPtr.Zero);
        return GetGUIThreadInfo(thread, ref info) && info.Focus != IntPtr.Zero ? info.Focus : window;
    }

    // Waits until the window's thread has handled what was posted before.
    static void Drain(IntPtr target) {
        IntPtr result;
        for (int i = 0; i < 2; i++) SendMessageTimeout(target, 0, IntPtr.Zero, IntPtr.Zero, 2, 5000, out result);
    }

    // Posts one key press; `modifiers` are virtual keys held meanwhile.
    public static void Key(IntPtr window, int vk, int[] modifiers) {
        IntPtr target = Focused(window);
        uint scan = MapVirtualKeyW((uint)vk, 0);
        uint thread = GetWindowThreadProcessId(target, IntPtr.Zero);
        uint self = GetCurrentThreadId();
        bool attached = modifiers.Length > 0 && AttachThreadInput(self, thread, true);
        byte[] saved = new byte[256];
        if (attached) {
            Drain(target);
            Thread.Sleep(150);
            GetKeyboardState(saved);
            byte[] held = (byte[])saved.Clone();
            foreach (int modifier in modifiers) held[modifier] = 0x80;
            if (Array.IndexOf(modifiers, 0x10) >= 0) held[0xA0] = 0x80;
            if (Array.IndexOf(modifiers, 0x11) >= 0) held[0xA2] = 0x80;
            if (Array.IndexOf(modifiers, 0x12) >= 0) held[0xA4] = 0x80;
            SetKeyboardState(held);
        }
        uint down = Array.IndexOf(modifiers, 0x12) >= 0 ? 0x0104u : 0x0100u;
        PostMessage(target, down, (IntPtr)vk, (IntPtr)(1 | (scan << 16)));
        Drain(target);
        Thread.Sleep(40);
        PostMessage(target, down + 1, (IntPtr)vk, (IntPtr)(1 | (scan << 16) | (3u << 30)));
        Drain(target);
        if (attached) {
            SetKeyboardState(saved);
            AttachThreadInput(self, thread, false);
        }
    }

    [DllImport("user32.dll")] static extern IntPtr RealChildWindowFromPoint(IntPtr parent, POINT point);
    [DllImport("user32.dll", CharSet = CharSet.Unicode)] static extern int GetClassNameW(IntPtr window, System.Text.StringBuilder name, int size);

    // The window a mouse message at a client point goes to, as Windows
    // routes the mouse: the child there, unless its hit test is transparent
    // at the point (a control under page content), which passes it to the
    // window itself.
    static IntPtr Under(IntPtr window, POINT point) {
        IntPtr child = RealChildWindowFromPoint(window, point);
        if (child == IntPtr.Zero || child == window) return window;
        var screen = point;
        ClientToScreen(window, ref screen);
        IntPtr hit;
        SendMessageTimeout(child, 0x0084, IntPtr.Zero, (IntPtr)((screen.Y << 16) | (screen.X & 0xFFFF)), 2, 5000, out hit);
        var name = new System.Text.StringBuilder(64);
        GetClassNameW(child, name, 64);
        Console.WriteLine("mouse at " + point.X + "," + point.Y + ": child " + name + " hit " + hit);
        return hit == (IntPtr)(-1) ? window : child;
    }

    [DllImport("user32.dll")] static extern int MapWindowPoints(IntPtr from, IntPtr to, ref POINT point, uint count);
    public struct POINT { public int X, Y; }

    // Posts a mouse action at a point of the window's client area to the
    // window or native control there, as the mouse does: `kind` is move,
    // click, rclick or dclick.
    public static void Mouse(IntPtr window, string kind, int x, int y, int[] modifiers) {
        var point = new POINT { X = x, Y = y };
        IntPtr target = Under(window, point);
        Place(window, x, y);
        Drain(target);
        MapWindowPoints(window, target, ref point, 1);
        IntPtr at = (IntPtr)((point.Y << 16) | (point.X & 0xFFFF));
        PostMessage(target, 0x0200, IntPtr.Zero, at);
        Drain(target);
        if (kind == "move") return;
        // Modifiers are held in the application thread's keyboard state and
        // in the messages' key flags (MK_SHIFT, MK_CONTROL).
        uint thread = GetWindowThreadProcessId(target, IntPtr.Zero);
        uint self = GetCurrentThreadId();
        bool attached = modifiers.Length > 0 && AttachThreadInput(self, thread, true);
        byte[] saved = new byte[256];
        if (attached) {
            Thread.Sleep(150);
            GetKeyboardState(saved);
            byte[] keys = (byte[])saved.Clone();
            foreach (int modifier in modifiers) keys[modifier] = 0x80;
            if (Array.IndexOf(modifiers, 0x10) >= 0) keys[0xA0] = 0x80;
            if (Array.IndexOf(modifiers, 0x11) >= 0) keys[0xA2] = 0x80;
            if (Array.IndexOf(modifiers, 0x12) >= 0) keys[0xA4] = 0x80;
            SetKeyboardState(keys);
        }
        int flags = (Array.IndexOf(modifiers, 0x10) >= 0 ? 4 : 0) | (Array.IndexOf(modifiers, 0x11) >= 0 ? 8 : 0);
        bool right = kind == "rclick";
        uint down = right ? 0x0204u : 0x0201u;
        IntPtr held = (IntPtr)((right ? 2 : 1) | flags);
        int presses = kind == "tclick" ? 3 : kind == "dclick" ? 2 : 1;
        for (int press = 0; press < presses; press++) {
            PostMessage(target, press == 1 ? 0x0203u : down, held, at);
            Drain(target);
            Thread.Sleep(40);
            PostMessage(target, down + 1, (IntPtr)flags, at);
            Drain(target);
        }
        if (attached) {
            SetKeyboardState(saved);
            AttachThreadInput(self, thread, false);
        }
    }

    // Turns the wheel by `notches` (positive away from the user) at a point of
    // the window's client area: WM_MOUSEWHEEL carries the screen point and goes
    // to the window, as Windows sends it to the focus window.
    public static void Wheel(IntPtr window, int x, int y, int notches) {
        var point = new POINT { X = x, Y = y };
        Place(window, x, y);
        ClientToScreen(window, ref point);
        IntPtr at = (IntPtr)((point.Y << 16) | (point.X & 0xFFFF));
        PostMessage(window, 0x020A, (IntPtr)((notches * 120) << 16), at);
        Drain(window);
    }

    // Presses the left button at one point of the window's client area, moves
    // the mouse with it held to another in steps, and releases it there: the
    // window or control under the press gets it all, as the mouse captured.
    public static void Drag(IntPtr window, int x1, int y1, int x2, int y2) {
        var start = new POINT { X = x1, Y = y1 };
        IntPtr target = Under(window, start);
        Func<int, int, IntPtr> at = (x, y) => {
            var point = new POINT { X = x, Y = y };
            MapWindowPoints(window, target, ref point, 1);
            return (IntPtr)((point.Y << 16) | (point.X & 0xFFFF));
        };
        PostMessage(target, 0x0200, IntPtr.Zero, at(x1, y1));
        Drain(target);
        PostMessage(target, 0x0201, (IntPtr)1, at(x1, y1));
        Drain(target);
        const int steps = 10;
        for (int step = 1; step <= steps; step++) {
            Thread.Sleep(30);
            PostMessage(target, 0x0200, (IntPtr)1, at(x1 + (x2 - x1) * step / steps, y1 + (y2 - y1) * step / steps));
            Drain(target);
        }
        Thread.Sleep(30);
        PostMessage(target, 0x0202, IntPtr.Zero, at(x2, y2));
        Drain(target);
    }

    [DllImport("user32.dll")] static extern short VkKeyScanW(char c);

    // Types characters, one at a time: a key press (with Shift when the
    // layout needs it) for those the keyboard layout has, as typing makes
    // them, else the character alone.
    public static void Type(IntPtr window, string text) {
        foreach (char c in text) {
            short scan = VkKeyScanW(c);
            int vk = scan & 0xFF, shift = (scan >> 8) & 0xFF;
            if (scan != -1 && (shift & ~1) == 0) {
                Key(window, vk, shift == 1 ? new[] { 0x10 } : new int[0]);
            } else {
                IntPtr target = Focused(window);
                PostMessage(target, 0x0102, (IntPtr)c, (IntPtr)1);
                Drain(target);
            }
            Thread.Sleep(90);
        }
    }
}
'@
$keys = @{
    enter = 0x0D; escape = 0x1B; esc = 0x1B; tab = 0x09; space = 0x20; backspace = 0x08; delete = 0x2E
    up = 0x26; down = 0x28; left = 0x25; right = 0x27; home = 0x24; end = 0x23; pageup = 0x21; pagedown = 0x22
    ctrl = 0x11; control = 0x11; shift = 0x10; alt = 0x12; comma = 0xBC; period = 0xBE; backquote = 0xC0
    backslash = 0xDC; slash = 0xBF; minus = 0xBD; equals = 0xBB; semicolon = 0xBA; quote = 0xDE
    bracketleft = 0xDB; bracketright = 0xDD; apps = 0x5D; contextmenu = 0x5D
}
function Get-VirtualKey([string]$name) {
    $lower = $name.ToLowerInvariant()
    if ($keys.ContainsKey($lower)) { return $keys[$lower] }
    if ($lower -match '^f([1-9]|1[0-2])$') { return 0x6F + [int]$Matches[1] }
    if ($name.Length -eq 1 -and $name -match '[A-Za-z0-9]') { return [int][char]$name.ToUpperInvariant() }
    throw "Unknown key '$name'"
}
function Save-Window([IntPtr]$handle, [string]$path) {
    $rect = New-Object Snapshot+RECT
    [void][Snapshot]::GetWindowRect($handle, [ref]$rect)
    $width = [Math]::Max(1, $rect.Right - $rect.Left); $height = [Math]::Max(1, $rect.Bottom - $rect.Top)
    $bitmap = New-Object System.Drawing.Bitmap $width, $height
    $graphics = [System.Drawing.Graphics]::FromImage($bitmap)
    $dc = $graphics.GetHdc(); [void][Snapshot]::PrintWindow($handle, $dc, 2); $graphics.ReleaseHdc($dc)
    $bitmap.Save($path)
    "${width}x${height}"
}
New-Item -ItemType Directory -Force $OutputDirectory | Out-Null
$profileDir = Join-Path $OutputDirectory 'profile'
New-Item -ItemType Directory -Force "$profileDir\Roaming", "$profileDir\Local" | Out-Null
$env:APPDATA = "$profileDir\Roaming"
$env:LOCALAPPDATA = "$profileDir\Local"
$start = @{ FilePath = $Executable; RedirectStandardOutput = "$OutputDirectory\stdout.log"; RedirectStandardError = "$OutputDirectory\stderr.log"; PassThru = $true }
if ($Arguments.Count) { $start.ArgumentList = $Arguments }
# On a CI runner, where nobody's cursor is moved, mouse steps put the
# cursor where they act. Drags park it off the window instead: moving it
# with no button down would send moves with none held into the drag.
if ($env:GITHUB_ACTIONS) {
    if ($Steps | Where-Object { $_ -match '^\s*drag:' }) { [Snapshot]::Park() } else { [Snapshot]::Follow = $true }
}
$process = Start-Process @start
Start-Sleep -Milliseconds ([int]($WaitSeconds * 1000))
$process.Refresh()
# Evaluates script in the application's first page (the workbench, when
# there is one) and saves its value, or why there is none.
function Invoke-Page([string]$Name, [string]$Expression) {
    $file = Join-Path $OutputDirectory "eval-$Name.txt"
    try {
        $port = if ($env:CDP_PORT) { [int]$env:CDP_PORT } else { 9333 }
        # The targets come as one array, which the pipeline then enumerates.
        $targets = Invoke-RestMethod "http://127.0.0.1:$port/json"
        $pages = @($targets | Where-Object { $_.type -eq 'page' })
        $page = @($pages | Where-Object { $_.url -like '*workbench*' }) + $pages | Select-Object -First 1
        $socket = [System.Net.WebSockets.ClientWebSocket]::new()
        $none = [Threading.CancellationToken]::None
        $socket.ConnectAsync([Uri]$page.webSocketDebuggerUrl, $none).Wait()
        $request = @{ id = 1; method = 'Runtime.evaluate'; params = @{ expression = $Expression; returnByValue = $true; awaitPromise = $true } } |
            ConvertTo-Json -Depth 5 -Compress
        $bytes = [Text.Encoding]::UTF8.GetBytes($request)
        $socket.SendAsync([ArraySegment[byte]]::new($bytes), [System.Net.WebSockets.WebSocketMessageType]::Text, $true, $none).Wait()
        $buffer = [byte[]]::new(1MB)
        do {
            $stream = [IO.MemoryStream]::new()
            do {
                $received = $socket.ReceiveAsync([ArraySegment[byte]]::new($buffer), $none).Result
                $stream.Write($buffer, 0, $received.Count)
            } while (-not $received.EndOfMessage)
            $reply = [Text.Encoding]::UTF8.GetString($stream.ToArray()) | ConvertFrom-Json -Depth 64
        } while ($reply.id -ne 1)
        $socket.Dispose()
        $text = if ($reply.result.exceptionDetails) {
            'exception: ' + ($reply.result.exceptionDetails | ConvertTo-Json -Depth 8 -Compress)
        } elseif ($reply.result.result.value -is [string]) {
            $reply.result.result.value
        } else {
            $reply.result.result.value | ConvertTo-Json -Depth 32
        }
        Set-Content $file $text
        "eval ${Name}: $($text.Length) characters"
    } catch {
        Set-Content $file "failed: $_"
        "eval ${Name} failed: $_"
    }
}
foreach ($step in $Steps | Where-Object { $_ }) {
    if ($process.HasExited) { break }
    $kind, $value = $step -split ':', 2
    $handle = $process.MainWindowHandle
    switch ($kind.Trim()) {
        'wait' { Start-Sleep -Milliseconds ([int]([double]$value * 1000)) }
        'key' { [Snapshot]::Key($handle, (Get-VirtualKey $value.Trim()), [int[]]@()) }
        'chord' {
            $parts = $value.Trim() -split '\+'
            $modifiers = [int[]]@($parts | Select-Object -SkipLast 1 | ForEach-Object { Get-VirtualKey $_ })
            [Snapshot]::Key($handle, (Get-VirtualKey $parts[-1]), $modifiers)
        }
        'type' { [Snapshot]::Type($handle, $value) }
        # UTF-8 text in base64, for characters a workflow input loses and for `;`.
        'type64' { [Snapshot]::Type($handle, [Text.Encoding]::UTF8.GetString([Convert]::FromBase64String($value.Trim()))) }
        # UTF-8 text in base64 pasted through the clipboard, for scripts that
        # synthesized characters lose on the runner.
        'paste64' {
            Set-Clipboard -Value ([Text.Encoding]::UTF8.GetString([Convert]::FromBase64String($value.Trim())))
            [Snapshot]::Key($handle, 0x56, @(0x11))
        }
        { $_ -in 'move', 'click', 'rclick', 'dclick', 'tclick' } {
            $x, $y, $held = $value -split ','
            $modifiers = [int[]]@(if ($held) { $held.Trim() -split '\+' | ForEach-Object { Get-VirtualKey $_ } })
            [Snapshot]::Mouse($handle, $kind.Trim(), [int]$x, [int]$y, $modifiers)
        }
        'wheel' {
            $x, $y, $notches = $value -split ','
            [Snapshot]::Wheel($handle, [int]$x, [int]$y, [int]$notches)
        }
        'drag' {
            $x1, $y1, $x2, $y2 = $value -split ','
            [Snapshot]::Drag($handle, [int]$x1, [int]$y1, [int]$x2, [int]$y2)
        }
        'style' { 'style: 0x{0:X8} ex 0x{1:X8}' -f [Snapshot]::GetWindowLongW($handle, -16), [Snapshot]::GetWindowLongW($handle, -20) }
        'size' { $w, $h = $value -split ','; [Snapshot]::Size($handle, [int]$w, [int]$h) }
        'shot' { "shot $($value.Trim()): $(Save-Window $handle (Join-Path $OutputDirectory "shot-$($value.Trim()).png"))" }
        'dump' {
            # The description is rewritten at most once a second, a second
            # after a change: wait for this state's.
            Start-Sleep -Milliseconds 2200
            $source = $env:NATIVEBOAT_DUMP_PAGE
            if ($source -and (Test-Path $source)) {
                Copy-Item $source (Join-Path $OutputDirectory "page-$($value.Trim()).txt")
                "dump $($value.Trim())"
            } else {
                "dump $($value.Trim()): no page description"
            }
        }
        'shotall' {
            # Every visible top-level window of the process, such as an
            # auxiliary window, numbered in z-order.
            $index = 0
            foreach ($window in [Snapshot]::Windows($process.Id)) {
                "shot $($value.Trim())-${index}: $(Save-Window $window (Join-Path $OutputDirectory "shot-$($value.Trim())-$index.png"))"
                $index++
            }
        }
        { $_ -in 'eval', 'eval64' } {
            $name, $script = $value -split '=', 2
            if ($kind.Trim() -eq 'eval64') { $script = [Text.Encoding]::UTF8.GetString([Convert]::FromBase64String($script)) }
            Invoke-Page $name.Trim() $script
        }
        default { throw "Unknown step '$step'" }
    }
    $process.Refresh()
}
if ($process.HasExited) {
    "exited with $($process.ExitCode)"
} else {
    $size = Save-Window $process.MainWindowHandle "$OutputDirectory\window.png"
    "window '$($process.MainWindowTitle)' $size working set $([int]($process.WorkingSet64 / 1MB)) MB"
    # Child processes may run as <name>-node.exe beside the executable.
    $childPath = $process.Path -replace '\.exe$', '-node.exe'
    $report = foreach ($running in Get-Process | Where-Object { $_.Path -eq $process.Path -or $_.Path -eq $childPath }) {
        $command = (Get-CimInstance Win32_Process -Filter "ProcessId=$($running.Id)").CommandLine
        # Working set, then private bytes: what the process holds, which
        # Windows does not trim.
        '{0} cpu {1:n1} s, {2} MB, private {3} MB, {4} threads: {5}' -f $running.Id, $running.TotalProcessorTime.TotalSeconds,
            [int]($running.WorkingSet64 / 1MB), [int]($running.PrivateMemorySize64 / 1MB), $running.Threads.Count, $command
        '  ' + [Snapshot]::Regions($running.Id)
        $running.Threads | Sort-Object TotalProcessorTime -Descending | Select-Object -First 5 |
            ForEach-Object { '  thread {0} cpu {1:n1} s' -f $_.Id, $_.TotalProcessorTime.TotalSeconds }
    }
    $report | Set-Content "$OutputDirectory\processes.txt"
    Stop-Process -Id $process.Id -Force
}
