package main

import (
	"testing"
	"time"
)

func TestBackoffStaysAtMax(t *testing.T) {
	b := Backoff{Base: 250 * time.Millisecond, Max: 5 * time.Second}
	for _, attempt := range []int{5, 64, 1000} {
		if got := b.Delay(attempt); got != b.Max {
			t.Errorf("Delay(%d) = %v, want %v", attempt, got, b.Max)
		}
	}
}
