import { useEffect } from "react";
import { useStore } from "../store";
import { getPendingLogCount } from "../commands";

/**
 * Keeps the "Update Logs (N)" badge accurate WITHOUT a live filesystem watcher.
 * Recomputes the cheap, stat-based count of new/grown logs:
 *  - when the DB opens or the source list changes, and
 *  - whenever the window regains focus (e.g. switching back after a play session).
 * Never ingests data — it only counts.
 *
 * (A live FSEvents watcher was removed: macOS FSEvents silently fails to deliver events
 *  on external/USB volumes, where many players keep their logs. Stat-based counting works
 *  on every volume.)
 */
export function usePendingLogCount() {
  const dbPath = useStore((s) => s.dbPath);
  const sources = useStore((s) => s.sources);
  const setPendingLogCount = useStore((s) => s.setPendingLogCount);

  useEffect(() => {
    if (!dbPath || sources.length === 0) {
      setPendingLogCount(0);
      return;
    }
    let cancelled = false;
    let running = false; // a slow count (cloud folder) must not pile up on every focus
    // The count runs on its own connection, so a scan can start and finish while it runs; its
    // result is then from before the scan and must not replace the count the scan sets.
    let scanSeen = false;
    const unsubscribe = useStore.subscribe((s, prev) => {
      if (s.isScanning && !prev.isScanning) scanSeen = true;
    });
    const refresh = () => {
      if (running) return;
      running = true;
      scanSeen = useStore.getState().isScanning;
      getPendingLogCount(sources)
        .then((n) => {
          if (!cancelled && !scanSeen && !useStore.getState().isScanning) setPendingLogCount(n);
        })
        .catch((e) => console.error("pending count failed:", e))
        .finally(() => {
          running = false;
        });
    };
    refresh();
    window.addEventListener("focus", refresh);
    return () => {
      cancelled = true;
      unsubscribe();
      window.removeEventListener("focus", refresh);
    };
  }, [dbPath, sources, setPendingLogCount]);
}
