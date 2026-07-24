// s3count: counting reverse proxy in front of an S3-compatible store.
// Attributes every request by method + inferred purpose so bucket-op cost
// can be measured per-purpose (wiki/measurement-plan.md §1).
package main

import (
	"encoding/json"
	"flag"
	"log"
	"net/http"
	"net/http/httputil"
	"net/url"
	"os"
	"regexp"
	"sync"
	"time"
)

type key struct{ Method, Purpose string }

var (
	mu     sync.Mutex
	counts = map[key]int64{}
	bytes  = map[key]int64{}
	start  = time.Now()
	recent []string

	reLTX   = regexp.MustCompile(`(?i)ltx|/wal|\.db-`)
	reLease = regexp.MustCompile(`(?i)lease|lock|\.lock`)
	reSnap  = regexp.MustCompile(`(?i)snapshot`)
)

func purpose(p string, q url.Values) string {
	switch {
	case q.Get("list-type") != "" || q.Get("prefix") != "" && p == "/":
		return "list"
	case reLease.MatchString(p):
		return "lease"
	case reSnap.MatchString(p):
		return "snapshot"
	case reLTX.MatchString(p):
		return "ltx"
	}
	return "other"
}

func main() {
	upstream := flag.String("upstream", "http://127.0.0.1:9000", "")
	listen := flag.String("listen", ":9500", "")
	stats := flag.String("stats", ":9501", "")
	flag.Parse()

	u, _ := url.Parse(*upstream)
	rp := httputil.NewSingleHostReverseProxy(u)

	go func() {
		mux := http.NewServeMux()
		mux.HandleFunc("/stats", func(w http.ResponseWriter, r *http.Request) {
			mu.Lock()
			defer mu.Unlock()
			out := map[string]any{
				"elapsed_s": time.Since(start).Seconds(),
				"ops":       map[string]int64{},
				"bytes":     map[string]int64{},
			}
			for k, v := range counts {
				out["ops"].(map[string]int64)[k.Method+" "+k.Purpose] = v
			}
			for k, v := range bytes {
				out["bytes"].(map[string]int64)[k.Method+" "+k.Purpose] = v
			}
			json.NewEncoder(w).Encode(out)
		})
		mux.HandleFunc("/recent", func(w http.ResponseWriter, r *http.Request) {
			mu.Lock()
			defer mu.Unlock()
			json.NewEncoder(w).Encode(recent)
		})
		mux.HandleFunc("/reset", func(w http.ResponseWriter, r *http.Request) {
			mu.Lock()
			counts = map[key]int64{}
			bytes = map[key]int64{}
			recent = nil
			start = time.Now()
			mu.Unlock()
			w.Write([]byte("ok"))
		})
		log.Fatal(http.ListenAndServe(*stats, mux))
	}()

	h := http.HandlerFunc(func(w http.ResponseWriter, r *http.Request) {
		k := key{r.Method, purpose(r.URL.Path, r.URL.Query())}
		mu.Lock()
		counts[k]++
		if r.ContentLength > 0 {
			bytes[k] += r.ContentLength
		}
		line := r.Method + " " + r.URL.Path
		if r.URL.RawQuery != "" {
			line += "?" + r.URL.RawQuery
		}
		recent = append(recent, line)
		if len(recent) > 400 {
			recent = recent[len(recent)-400:]
		}
		mu.Unlock()
		rp.ServeHTTP(w, r)
	})
	log.Printf("s3count listening %s -> %s (stats %s)", *listen, *upstream, *stats)
	if err := http.ListenAndServe(*listen, h); err != nil {
		log.Fatal(err)
		os.Exit(1)
	}
}


