package main

import (
	"bufio"
	"bytes"
	"context"
	"encoding/json"
	"errors"
	"fmt"
	"io"
	"os"
	"time"
)

type Event struct {
	ID   string          `json:"id"`
	Type string          `json:"type"`
	Data json.RawMessage `json:"data"`
}

func parseEvent(line []byte) (Event, error) {
	var ev Event
	if err := json.Unmarshal(line, &ev); err != nil {
		return Event{}, err
	}
	if ev.ID == "" {
		return Event{}, errors.New("event has no id")
	}
	if ev.Type == "" {
		return Event{}, fmt.Errorf("event %s has no type", ev.ID)
	}
	return ev, nil
}

// readAll calls handle for each event in the file, in order.
func readAll(path string, handle func(Event)) error {
	f, err := os.Open(path)
	if err != nil {
		return err
	}
	defer f.Close()
	scanner := bufio.NewScanner(f)
	for n := 1; scanner.Scan(); n++ {
		if len(scanner.Bytes()) == 0 {
			continue
		}
		ev, err := parseEvent(scanner.Bytes())
		if err != nil {
			return fmt.Errorf("%s:%d: %w", path, n, err)
		}
		handle(ev)
	}
	return scanner.Err()
}

// follow is readAll for a file that other programs append to. It returns when ctx ends.
func follow(ctx context.Context, path string, handle func(Event)) error {
	f, err := os.Open(path)
	if err != nil {
		return err
	}
	defer f.Close()
	r := bufio.NewReader(f)
	wait := Backoff{Base: 250 * time.Millisecond, Max: 5 * time.Second}
	idle := 0
	var line []byte
	for n := 1; ; {
		chunk, err := r.ReadBytes('\n')
		line = append(line, chunk...)
		if err == io.EOF {
			select {
			case <-ctx.Done():
				return nil
			case <-time.After(wait.Delay(idle)):
			}
			idle++
			continue
		}
		if err != nil {
			return err
		}
		idle = 0
		if len(bytes.TrimSpace(line)) > 0 {
			ev, err := parseEvent(line)
			if err != nil {
				return fmt.Errorf("%s:%d: %w", path, n, err)
			}
			handle(ev)
		}
		line = line[:0]
		n++
	}
}
