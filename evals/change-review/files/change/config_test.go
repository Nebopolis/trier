package main

import (
	"testing"
	"time"
)

func TestParseConfigDefaultsTimeout(t *testing.T) {
	cfg, err := parseConfig([]byte(`{"endpoints": [{"name": "a", "url": "https://a.example.com/", "secret": "k"}]}`))
	if err != nil {
		t.Fatal(err)
	}
	if got := cfg.Endpoints[0].Timeout; got != 10*time.Second {
		t.Errorf("timeout = %v, want 10s", got)
	}
}

func TestParseConfigReadsMaxAttempts(t *testing.T) {
	cfg, err := parseConfig([]byte(`{"endpoints": [{"name": "a", "url": "https://a.example.com/", "secret": "k", "max_attempts": 5}]}`))
	if err != nil {
		t.Fatal(err)
	}
	if got := cfg.Endpoints[0].MaxAttempts; got != 5 {
		t.Errorf("max attempts = %d, want 5", got)
	}
}

func TestParseConfigRejects(t *testing.T) {
	cases := map[string]string{
		"no endpoints":      `{"endpoints": []}`,
		"ftp url":           `{"endpoints": [{"name": "a", "url": "ftp://a.example.com/", "secret": "k"}]}`,
		"no secret":         `{"endpoints": [{"name": "a", "url": "https://a.example.com/"}]}`,
		"negative attempts": `{"endpoints": [{"name": "a", "url": "https://a.example.com/", "secret": "k", "max_attempts": -1}]}`,
		"duplicate name":    `{"endpoints": [{"name": "a", "url": "https://a.example.com/", "secret": "k"}, {"name": "a", "url": "https://b.example.com/", "secret": "k"}]}`,
	}
	for name, data := range cases {
		if _, err := parseConfig([]byte(data)); err == nil {
			t.Errorf("%s: parseConfig accepted it", name)
		}
	}
}
