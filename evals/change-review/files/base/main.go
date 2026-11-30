package main

import (
	"context"
	"encoding/json"
	"flag"
	"log"
	"os"
	"os/signal"
)

type failedRecord struct {
	Endpoint string `json:"endpoint"`
	Event    Event  `json:"event"`
}

func main() {
	configPath := flag.String("config", "hookcast.json", "endpoint config")
	eventsPath := flag.String("events", "events.jsonl", "events to send, one JSON object per line")
	failedPath := flag.String("failed", "failed.jsonl", "where events that an endpoint did not accept are written")
	keepReading := flag.Bool("follow", false, "keep reading the events file as it grows")
	flag.Parse()

	cfg, err := LoadConfig(*configPath)
	if err != nil {
		log.Fatal(err)
	}
	failed, err := os.OpenFile(*failedPath, os.O_CREATE|os.O_APPEND|os.O_WRONLY, 0o644)
	if err != nil {
		log.Fatal(err)
	}
	defer failed.Close()
	failedOut := json.NewEncoder(failed)

	ctx, stop := signal.NotifyContext(context.Background(), os.Interrupt)
	defer stop()

	handle := func(ev Event) {
		for _, ep := range cfg.Endpoints {
			err := Deliver(ctx, ep, ev)
			if err == nil {
				continue
			}
			log.Printf("%s: event %s: %v", ep.Name, ev.ID, err)
			if err := failedOut.Encode(failedRecord{Endpoint: ep.Name, Event: ev}); err != nil {
				log.Fatalf("write %s: %v", *failedPath, err)
			}
		}
	}

	if *keepReading {
		err = follow(ctx, *eventsPath, handle)
	} else {
		err = readAll(*eventsPath, handle)
	}
	if err != nil {
		log.Fatal(err)
	}
}
