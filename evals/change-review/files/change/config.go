package main

import (
	"encoding/json"
	"errors"
	"fmt"
	"net/url"
	"os"
	"time"
)

const defaultTimeout = 10 * time.Second

type Config struct {
	Endpoints []Endpoint
}

type Endpoint struct {
	Name        string
	URL         *url.URL
	Secret      []byte
	Timeout     time.Duration
	MaxAttempts int
}

type rawEndpoint struct {
	Name           string `json:"name"`
	URL            string `json:"url"`
	Secret         string `json:"secret"`
	TimeoutSeconds int    `json:"timeout_seconds"`
	MaxAttempts    int    `json:"max_attempts"`
}

type rawConfig struct {
	Endpoints []rawEndpoint `json:"endpoints"`
}

func LoadConfig(path string) (Config, error) {
	data, err := os.ReadFile(path)
	if err != nil {
		return Config{}, err
	}
	return parseConfig(data)
}

func parseConfig(data []byte) (Config, error) {
	var raw rawConfig
	if err := json.Unmarshal(data, &raw); err != nil {
		return Config{}, fmt.Errorf("config: %w", err)
	}
	if len(raw.Endpoints) == 0 {
		return Config{}, errors.New("config: no endpoints")
	}
	var cfg Config
	seen := map[string]bool{}
	for i, r := range raw.Endpoints {
		ep, err := r.endpoint()
		if err != nil {
			return Config{}, fmt.Errorf("config: endpoint %d: %w", i+1, err)
		}
		if seen[ep.Name] {
			return Config{}, fmt.Errorf("config: endpoint name %q used twice", ep.Name)
		}
		seen[ep.Name] = true
		cfg.Endpoints = append(cfg.Endpoints, ep)
	}
	return cfg, nil
}

func (r rawEndpoint) endpoint() (Endpoint, error) {
	if r.Name == "" {
		return Endpoint{}, errors.New("name is empty")
	}
	u, err := url.Parse(r.URL)
	if err != nil {
		return Endpoint{}, fmt.Errorf("%s: url: %w", r.Name, err)
	}
	if u.Scheme != "http" && u.Scheme != "https" {
		return Endpoint{}, fmt.Errorf("%s: url must be http or https, got %q", r.Name, r.URL)
	}
	if u.Host == "" {
		return Endpoint{}, fmt.Errorf("%s: url has no host", r.Name)
	}
	if r.Secret == "" {
		return Endpoint{}, fmt.Errorf("%s: secret is empty", r.Name)
	}
	timeout := defaultTimeout
	switch {
	case r.TimeoutSeconds < 0:
		return Endpoint{}, fmt.Errorf("%s: timeout_seconds is negative", r.Name)
	case r.TimeoutSeconds > 0:
		timeout = time.Duration(r.TimeoutSeconds) * time.Second
	}
	if r.MaxAttempts < 0 {
		return Endpoint{}, fmt.Errorf("%s: max_attempts is negative", r.Name)
	}
	return Endpoint{
		Name:        r.Name,
		URL:         u,
		Secret:      []byte(r.Secret),
		Timeout:     timeout,
		MaxAttempts: r.MaxAttempts,
	}, nil
}
