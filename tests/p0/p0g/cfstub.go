// cfstub: a stand-in for the Cloudflare v4 API, used to test whether
// `CF_API_BASE_URL=... wrangler deploy` routes its ENTIRE deploy path to a
// custom endpoint, or whether some code path still reaches api.cloudflare.com
// (the wrangler-legacy bug class, PLAN.md G0.7).
package main

import (
	"encoding/json"
	"fmt"
	"io"
	"log"
	"net/http"
	"os"
	"strings"
	"sync"
)

var (
	mu  sync.Mutex
	hit []string
)

func rec(format string, a ...any) {
	mu.Lock()
	hit = append(hit, fmt.Sprintf(format, a...))
	mu.Unlock()
}

func ok(w http.ResponseWriter, result any) {
	w.Header().Set("content-type", "application/json")
	json.NewEncoder(w).Encode(map[string]any{
		"success": true, "errors": []any{}, "messages": []any{}, "result": result,
	})
}

func main() {
	port := os.Getenv("PORT")
	if port == "" {
		port = "8787"
	}
	mux := http.NewServeMux()

	mux.HandleFunc("/__hits", func(w http.ResponseWriter, r *http.Request) {
		mu.Lock()
		defer mu.Unlock()
		json.NewEncoder(w).Encode(hit)
	})

	mux.HandleFunc("/", func(w http.ResponseWriter, r *http.Request) {
		body, _ := io.ReadAll(io.LimitReader(r.Body, 8<<20))
		rec("%s %s (%d bytes) ct=%s", r.Method, r.URL.Path, len(body), r.Header.Get("Content-Type"))
		if r.Method == "PUT" && strings.Contains(r.URL.Path, "/workers/scripts/") {
			os.WriteFile("/tmp/upload.body", body, 0644)
			os.WriteFile("/tmp/upload.ct", []byte(r.Header.Get("Content-Type")), 0644)
		}
		p := r.URL.Path
		switch {
		case strings.Contains(p, "/memberships"):
			ok(w, []any{map[string]any{"id": "m1", "account": map[string]any{"id": "acct-test", "name": "test"}}})
		case strings.Contains(p, "/accounts") && strings.HasSuffix(p, "/subscriptions"):
			ok(w, []any{})
		case strings.Contains(p, "/user/tokens/verify"):
			ok(w, map[string]any{"id": "tok", "status": "active"})
		case strings.HasSuffix(p, "/workers/scripts"):
			ok(w, []any{}) // list; wrangler calls .find() on this
		case strings.HasSuffix(p, "/secrets"):
			ok(w, []any{})
		case strings.Contains(p, "/schedules"):
			ok(w, map[string]any{"schedules": []any{}})
		case strings.Contains(p, "/deployments") && r.Method == "GET":
			ok(w, map[string]any{"deployments": []any{}})
		case strings.Contains(p, "/deployments"):
			ok(w, map[string]any{"id": "d1", "number": 1})
		case strings.Contains(p, "/workers/domains"):
			ok(w, []any{})
		case strings.Contains(p, "/domains") || strings.Contains(p, "/routes"):
			ok(w, []any{})
		case strings.Contains(p, "/workers/services/") && r.Method == "GET":
			// wrangler reads the existing service to diff bindings/migrations
			ok(w, map[string]any{
				"id": "cells-do-test", "created_on": "2026-01-01T00:00:00Z",
				"default_environment": map[string]any{
					"environment": "production",
					"created_on":  "2026-01-01T00:00:00Z",
					"script": map[string]any{
						"id": "cells-do-test", "tag": "t1", "etag": "e1",
						"created_on": "2026-01-01T00:00:00Z", "modified_on": "2026-01-01T00:00:00Z",
						"migration_tag": "", "usage_model": "standard",
						"handlers": []string{"fetch"}, "placement_mode": "",
						"last_deployed_from": "api",
					},
				},
			})
		case strings.Contains(p, "/workers/scripts") || strings.Contains(p, "/workers/services"):
			// the actual upload
			ok(w, map[string]any{
				"id": "cells-do-test", "etag": "e2", "deployment_id": "d1",
				"tag": "t2", "migration_tag": "v1",
				"startup_time_ms": 1, "available_on_subdomain": false,
				"handlers": []string{"fetch"},
			})
		case strings.Contains(p, "/subdomain"):
			ok(w, map[string]any{"subdomain": "test"})
		default:
			ok(w, map[string]any{})
		}
	})
	log.Printf("cfstub on :%s", port)
	log.Fatal(http.ListenAndServe(":"+port, mux))
}


