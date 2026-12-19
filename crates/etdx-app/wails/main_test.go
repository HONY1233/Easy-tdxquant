package main

import (
	"io"
	"net/http"
	"net/http/httptest"
	"path/filepath"
	"strings"
	"testing"
	"time"

	"github.com/wailsapp/wails/v3/pkg/application"
)

func TestWebviewUserDataDirPrefersExplicitOverride(t *testing.T) {
	t.Setenv("ETDX_WEBVIEW2_USER_DATA", "/custom/data")
	if got := webviewUserDataDir(); got != "/custom/data" {
		t.Fatalf("webviewUserDataDir() = %q, want explicit override", got)
	}
}

func TestWebviewUserDataDirFallsBackToLocalAppData(t *testing.T) {
	t.Setenv("ETDX_WEBVIEW2_USER_DATA", "")
	base := t.TempDir()
	t.Setenv("LOCALAPPDATA", base)
	want := filepath.Join(base, "etdx", "wails-webview2")
	if got := webviewUserDataDir(); got != want {
		t.Fatalf("webviewUserDataDir() = %q, want %q", got, want)
	}
}

func TestBrowserPathFromEnvFallbacks(t *testing.T) {
	t.Setenv("ETDX_WEBVIEW2_DIR", "/embedded/runtime")
	if got := browserPathFromEnv(); got != "/embedded/runtime" {
		t.Fatalf("browserPathFromEnv() = %q, want ETDX_WEBVIEW2_DIR", got)
	}
	t.Setenv("ETDX_WEBVIEW2_DIR", "")
	t.Setenv("WEBVIEW2_BROWSER_EXECUTABLE_FOLDER", "/system/runtime")
	if got := browserPathFromEnv(); got != "/system/runtime" {
		t.Fatalf("browserPathFromEnv() = %q, want WEBVIEW2_BROWSER_EXECUTABLE_FOLDER", got)
	}
}

func TestInstanceIDIsStableAndScopedToPath(t *testing.T) {
	root := t.TempDir()
	base := filepath.Join(root, "etdx", "webview2-data")
	equivalent := base + string(filepath.Separator) + ".." + string(filepath.Separator) + "webview2-data"
	first := instanceID(base)
	if !strings.HasPrefix(first, "etdx-") || len(first) != len("etdx-")+32 {
		t.Fatalf("instanceID() = %q, want etdx- plus 32 hex chars", first)
	}
	if got := instanceID(base); got != first {
		t.Fatalf("instanceID() not stable: %q then %q", first, got)
	}
	if got := instanceID(equivalent); got != first {
		t.Fatalf("instanceID() differs for equivalent path: %q vs %q", got, first)
	}
	if other := instanceID(filepath.Join(root, "other", "webview2-data")); other == first {
		t.Fatalf("instanceID() collided across data directories: %q", other)
	}
	if empty := instanceID(""); empty != instanceID("") || !strings.HasPrefix(empty, "etdx-") {
		t.Fatalf("instanceID(\"\") = %q, want stable fallback", empty)
	}
}

func TestSingleInstanceOptionsNotifyCallback(t *testing.T) {
	called := 0
	opts := singleInstanceOptionsFor(false, "/tmp/etdx-test-data", func() { called++ })
	if opts == nil || opts.UniqueID != instanceID("/tmp/etdx-test-data") {
		t.Fatalf("singleInstanceOptions() returned wrong UniqueID: %#v", opts)
	}
	opts.OnSecondInstanceLaunch(application.SecondInstanceData{Args: []string{"etdx.exe"}})
	if called != 1 {
		t.Fatalf("OnSecondInstanceLaunch called callback %d times, want 1", called)
	}
	if smoke := singleInstanceOptionsFor(true, "/tmp/etdx-test-data", nil); smoke != nil {
		t.Fatalf("smoke mode must not take the single-instance lock: %#v", smoke)
	}
}

func TestCapabilityProbePassed(t *testing.T) {
	for _, caps := range []string{"pdf=1 widevine=1", "pdf=1 widevine=1 extra"} {
		if !capabilityProbePassed(caps) {
			t.Fatalf("capabilityProbePassed(%q) = false, want true", caps)
		}
	}
	for _, caps := range []string{"pdf=0 widevine=1", "pdf=1 widevine=0", "pdf=0 widevine=0", ""} {
		if capabilityProbePassed(caps) {
			t.Fatalf("capabilityProbePassed(%q) = true, want false", caps)
		}
	}
}

func TestSmokeAssetHandler(t *testing.T) {
	smoke := smokeAssetHandler(true)
	rec := httptest.NewRecorder()
	smoke.ServeHTTP(rec, httptest.NewRequest(http.MethodGet, "/", nil))
	if rec.Code != http.StatusOK {
		t.Fatalf("smoke / status = %d, want 200", rec.Code)
	}
	if !strings.Contains(rec.Body.String(), `wails.Events.Emit("etdx:caps"`) {
		t.Fatal("smoke probe page does not emit etdx:caps")
	}

	rec = httptest.NewRecorder()
	smoke.ServeHTTP(rec, httptest.NewRequest(http.MethodGet, "/other", nil))
	if rec.Code != http.StatusNotFound {
		t.Fatalf("smoke /other status = %d, want 404", rec.Code)
	}

	normal := smokeAssetHandler(false)
	rec = httptest.NewRecorder()
	normal.ServeHTTP(rec, httptest.NewRequest(http.MethodGet, "/", nil))
	if rec.Code != http.StatusNotFound {
		t.Fatalf("normal / status = %d, want 404", rec.Code)
	}
}

func TestHealthEndpoint(t *testing.T) {
	if got := healthEndpoint("http://127.0.0.1:8787/"); got != "http://127.0.0.1:8787/api/health" {
		t.Fatalf("healthEndpoint() = %q", got)
	}
	if got := healthEndpoint("http://127.0.0.1:8787"); got != "http://127.0.0.1:8787/api/health" {
		t.Fatalf("healthEndpoint() = %q", got)
	}
}

func TestWaitForConsoleReadySucceedsWhenHealthy(t *testing.T) {
	server := httptest.NewServer(http.HandlerFunc(func(w http.ResponseWriter, r *http.Request) {
		if r.URL.Path != "/api/health" {
			http.NotFound(w, r)
			return
		}
		w.WriteHeader(http.StatusOK)
	}))
	defer server.Close()
	client := &http.Client{Timeout: time.Second}
	if !waitForConsoleReady(make(chan struct{}), client, healthEndpoint(server.URL), time.Second, 10*time.Millisecond) {
		t.Fatal("waitForConsoleReady() = false, want true")
	}
}

func TestWaitForConsoleReadyTimesOut(t *testing.T) {
	server := httptest.NewServer(http.HandlerFunc(func(w http.ResponseWriter, r *http.Request) {
		w.WriteHeader(http.StatusServiceUnavailable)
	}))
	defer server.Close()
	client := &http.Client{Timeout: time.Second}
	if waitForConsoleReady(make(chan struct{}), client, healthEndpoint(server.URL), 60*time.Millisecond, 10*time.Millisecond) {
		t.Fatal("waitForConsoleReady() = true, want timeout")
	}
}

func TestWaitForConsoleReadyStopsOnSignal(t *testing.T) {
	server := httptest.NewServer(http.HandlerFunc(func(w http.ResponseWriter, r *http.Request) {
		w.WriteHeader(http.StatusServiceUnavailable)
	}))
	defer server.Close()
	stop := make(chan struct{})
	close(stop)
	client := &http.Client{Timeout: time.Second}
	start := time.Now()
	if waitForConsoleReady(stop, client, healthEndpoint(server.URL), time.Second, 10*time.Millisecond) {
		t.Fatal("waitForConsoleReady() = true, want stopped")
	}
	if elapsed := time.Since(start); elapsed > 500*time.Millisecond {
		t.Fatalf("waitForConsoleReady() took %v after stop signal", elapsed)
	}
}

func TestWatchParentQuitsOnEOF(t *testing.T) {
	reader, writer := io.Pipe()
	done := make(chan struct{})
	watchParent(reader, true, func() { close(done) })
	_ = writer.Close()
	select {
	case <-done:
	case <-time.After(time.Second):
		t.Fatal("watchParent did not quit after stdin reached EOF")
	}
}

func TestWatchParentDisabledDoesNothing(t *testing.T) {
	reader, writer := io.Pipe()
	defer reader.Close()
	done := make(chan struct{}, 1)
	watchParent(reader, false, func() { done <- struct{}{} })
	_ = writer.Close()
	select {
	case <-done:
		t.Fatal("disabled watchParent called quit")
	case <-time.After(50 * time.Millisecond):
	}
}
