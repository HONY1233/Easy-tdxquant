package main

import (
	"io"
	"net/http"
	"net/http/httptest"
	"path/filepath"
	"strings"
	"testing"
	"time"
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
