package main

import (
	"crypto/sha256"
	"encoding/hex"
	"flag"
	"fmt"
	"io"
	"log"
	"net/http"
	"os"
	"path/filepath"
	"runtime"
	"strings"
	"sync"
	"time"

	"github.com/wailsapp/wails/v3/pkg/application"
	"github.com/wailsapp/wails/v3/pkg/events"
)

const (
	consoleStartupTimeout = 30 * time.Second
	consolePollInterval   = 200 * time.Millisecond
	smokeTimeout          = 25 * time.Second
)

const loadingConsoleHTML = `<!doctype html>
<html lang="zh-CN"><head><meta charset="utf-8"><title>etdx 控制台</title>
<style>
body{font-family:system-ui,-apple-system,"Segoe UI",sans-serif;background:#f5f6f8;color:#1f2329;margin:0;padding:48px}
main{max-width:640px;margin:0 auto;background:#fff;border:1px solid #e5e6eb;border-radius:12px;padding:32px;text-align:center}
h1{font-size:20px;margin:0 0 12px}
p{line-height:1.7;margin:8px 0;color:#4e5969}
.spinner{width:28px;height:28px;margin:24px auto 0;border:3px solid #e5e6eb;border-top-color:#1664ff;border-radius:50%;animation:spin 1s linear infinite}
@keyframes spin{to{transform:rotate(360deg)}}
</style></head>
<body><main>
<h1>正在启动 etdx 控制台</h1>
<p>首次启动会解压运行时并预热行情连接，请稍候…</p>
<div class="spinner"></div>
</main></body></html>`

const failedConsoleHTML = `<!doctype html>
<html lang="zh-CN"><head><meta charset="utf-8"><title>etdx 控制台</title>
<style>
body{font-family:system-ui,-apple-system,"Segoe UI",sans-serif;background:#f5f6f8;color:#1f2329;margin:0;padding:48px}
main{max-width:640px;margin:0 auto;background:#fff;border:1px solid #e5e6eb;border-radius:12px;padding:32px}
h1{font-size:20px;margin:0 0 12px}
p{line-height:1.7;margin:8px 0;color:#4e5969}
code{background:#f2f3f5;padding:2px 6px;border-radius:4px;font-size:13px}
</style></head>
<body><main>
<h1>控制台没有启动</h1>
<p>本地服务在限定时间内没有通过健康检查，通常是端口被占用或数据库目录不可写。</p>
<p>请关闭本窗口后重试；也可以先用 <code>etdx doctor</code> 查看环境。</p>
</main></body></html>`

const smokeProbeHTML = `<!doctype html>
<html lang="zh-CN"><head><meta charset="utf-8"><title>etdx smoke probe</title></head>
<body><p>etdx Wails smoke probe</p>
<script type="module">
import * as wails from "/wails/runtime.js";

var settled = false;
var timeout = setTimeout(function () { finish(0); }, 8000);
function finish(widevine) {
  if (settled) { return; }
  settled = true;
  clearTimeout(timeout);
  var text = "pdf=" + (navigator.pdfViewerEnabled ? 1 : 0) + " widevine=" + widevine;
  wails.Events.Emit("etdx:caps", text);
}
try {
  navigator.requestMediaKeySystemAccess("com.widevine.alpha", [{
    initDataTypes: ["cenc"],
    audioCapabilities: [{ contentType: "audio/mp4; codecs=\"mp4a.40.2\"" }],
    videoCapabilities: [{ contentType: "video/mp4; codecs=\"avc1.42E01E\"" }]
  }]).then(function () { finish(1); }, function () { finish(0); });
} catch (e) {
  finish(0);
}
</script></body></html>`

func browserPathFromEnv() string {
	if value := os.Getenv("ETDX_WEBVIEW2_DIR"); value != "" {
		return value
	}
	return os.Getenv("WEBVIEW2_BROWSER_EXECUTABLE_FOLDER")
}

func webviewUserDataDir() string {
	if value := os.Getenv("ETDX_WEBVIEW2_USER_DATA"); value != "" {
		return value
	}
	base := os.Getenv("LOCALAPPDATA")
	if base == "" {
		if dir, err := os.UserConfigDir(); err == nil {
			base = dir
		}
	}
	if base == "" {
		return ""
	}
	return filepath.Join(base, "etdx", "wails-webview2")
}

func smokeAssetHandler(smoke bool) http.Handler {
	return http.HandlerFunc(func(w http.ResponseWriter, r *http.Request) {
		if smoke && r.URL.Path == "/" {
			w.Header().Set("Content-Type", "text/html; charset=utf-8")
			_, _ = io.WriteString(w, smokeProbeHTML)
			return
		}
		http.NotFound(w, r)
	})
}

func capabilityProbePassed(caps string) bool {
	return strings.Contains(caps, "pdf=1") && strings.Contains(caps, "widevine=1")
}

func watchParent(input io.Reader, enabled bool, quit func()) {
	if !enabled || quit == nil {
		return
	}
	go func() {
		_, _ = io.Copy(io.Discard, input)
		quit()
	}()
}

func timingEnabled() bool {
	return os.Getenv("ETDX_GUI_TIMING") != ""
}

// instanceID scopes single-instance activation to one data directory without
// exposing a path in the Win32 mutex or window class name.
func instanceID(userDataPath string) string {
	key := strings.TrimSpace(userDataPath)
	if key == "" {
		key = "default"
	} else if abs, err := filepath.Abs(key); err == nil {
		key = abs
	}
	key = filepath.Clean(key)
	if runtime.GOOS == "windows" {
		key = strings.ToLower(strings.ReplaceAll(key, `\`, "/"))
	}
	sum := sha256.Sum256([]byte(key))
	return "etdx-" + hex.EncodeToString(sum[:16])
}

func singleInstanceOptions(userDataPath string, onActivate func()) *application.SingleInstanceOptions {
	return &application.SingleInstanceOptions{
		UniqueID: instanceID(userDataPath),
		OnSecondInstanceLaunch: func(_ application.SecondInstanceData) {
			if onActivate != nil {
				onActivate()
			}
		},
	}
}

func singleInstanceOptionsFor(
	smoke bool,
	userDataPath string,
	onActivate func(),
) *application.SingleInstanceOptions {
	if smoke {
		return nil
	}
	return singleInstanceOptions(userDataPath, onActivate)
}

func healthEndpoint(targetURL string) string {
	return strings.TrimRight(targetURL, "/") + "/api/health"
}

func consoleHealthy(client *http.Client, endpoint string) bool {
	response, err := client.Get(endpoint)
	if err != nil {
		return false
	}
	_, _ = io.Copy(io.Discard, response.Body)
	_ = response.Body.Close()
	return response.StatusCode == http.StatusOK
}

func waitForConsoleReady(
	stop <-chan struct{},
	client *http.Client,
	endpoint string,
	timeout time.Duration,
	interval time.Duration,
) bool {
	deadline := time.Now().Add(timeout)
	for {
		select {
		case <-stop:
			return false
		default:
		}
		if consoleHealthy(client, endpoint) {
			return true
		}
		if !time.Now().Before(deadline) {
			return false
		}
		timer := time.NewTimer(interval)
		select {
		case <-stop:
			timer.Stop()
			return false
		case <-timer.C:
		}
	}
}

func main() {
	started := time.Now()
	targetURL := flag.String("url", "", "console URL to display")
	smoke := flag.Bool("smoke", false, "run the embedded capability probe and exit")
	waitForConsole := flag.Bool("wait", false, "show a loading page until the console URL is healthy")
	errorMode := flag.Bool("error", false, "show the failed-console page")
	flag.Parse()

	browserPath := browserPathFromEnv()
	userDataPath := webviewUserDataDir()
	if userDataPath != "" {
		_ = os.MkdirAll(userDataPath, 0o755)
	}

	stop := make(chan struct{})
	var stopOnce sync.Once
	stopPolling := func() {
		stopOnce.Do(func() { close(stop) })
	}
	timing := timingEnabled()

	var window *application.WebviewWindow
	windowReady := make(chan struct{})
	activateExistingWindow := func() {
		<-windowReady
		if window == nil {
			return
		}
		window.Show()
		window.Restore()
		window.Focus()
	}
	// The capability probe must never be skipped by an already-running app:
	// smoke builds do not take the single-instance lock.
	singleInstance := singleInstanceOptionsFor(*smoke, userDataPath, func() {
		if timing {
			fmt.Printf("GUI_TIMING shell_activated=%dms\n", time.Since(started).Milliseconds())
		}
		activateExistingWindow()
	})

	app := application.New(application.Options{
		Name:           "etdx",
		Description:    "etdx 控制台",
		SingleInstance: singleInstance,
		Windows: application.WindowsOptions{
			WebviewBrowserPath:  browserPath,
			WebviewUserDataPath: userDataPath,
		},
		Assets: application.AssetOptions{
			Handler: smokeAssetHandler(*smoke),
		},
	})
	watchParent(os.Stdin, os.Getenv("ETDX_PARENT_WATCH") != "", func() {
		stopPolling()
		app.Quit()
	})

	windowOptions := application.WebviewWindowOptions{
		Title:     "etdx 控制台",
		Width:     1360,
		Height:    900,
		MinWidth:  960,
		MinHeight: 640,
	}
	switch {
	case *smoke:
		windowOptions.URL = "/"
		finished := make(chan struct{})
		go func() {
			select {
			case <-finished:
			case <-time.After(smokeTimeout):
				fmt.Println("WEBVIEW2_CAPS timeout")
				os.Exit(1)
			}
		}()
		app.Event.On("etdx:caps", func(event *application.CustomEvent) {
			caps := fmt.Sprint(event.Data)
			fmt.Printf("WEBVIEW2_CAPS %s\n", caps)
			close(finished)
			if capabilityProbePassed(caps) {
				os.Exit(0)
			}
			os.Exit(1)
		})
	case *errorMode:
		windowOptions.HTML = failedConsoleHTML
	default:
		if *targetURL == "" {
			log.Fatal("--url is required")
		}
		if *waitForConsole {
			windowOptions.HTML = loadingConsoleHTML
		} else {
			windowOptions.URL = *targetURL
		}
	}

	window = app.Window.NewWithOptions(windowOptions)
	close(windowReady)
	window.OnWindowEvent(events.Common.WindowClosing, func(_ *application.WindowEvent) {
		stopPolling()
	})
	if timing {
		window.OnWindowEvent(events.Common.WindowShow, func(_ *application.WindowEvent) {
			fmt.Printf("GUI_TIMING shell_window_show=%dms\n", time.Since(started).Milliseconds())
		})
	}
	if *waitForConsole && !*smoke && !*errorMode {
		go func() {
			ready := waitForConsoleReady(
				stop,
				&http.Client{Timeout: 2 * time.Second},
				healthEndpoint(*targetURL),
				consoleStartupTimeout,
				consolePollInterval,
			)
			select {
			case <-stop:
				return
			default:
			}
			if ready {
				if timing {
					fmt.Printf("GUI_TIMING shell_console_ready=%dms\n", time.Since(started).Milliseconds())
				}
				window.SetURL(*targetURL)
				if timing {
					fmt.Printf("GUI_TIMING shell_navigated=%dms\n", time.Since(started).Milliseconds())
				}
				return
			}
			if timing {
				fmt.Printf("GUI_TIMING shell_console_timeout=%dms\n", time.Since(started).Milliseconds())
			}
			window.SetHTML(failedConsoleHTML)
		}()
	}

	if err := app.Run(); err != nil {
		log.Fatal(err)
	}
}
