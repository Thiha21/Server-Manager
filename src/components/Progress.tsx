import { useState, useEffect } from "react";
import { listen } from "@tauri-apps/api/event";

type Step = { job: string; n: number; of: number; label: string };
export function Progress({ job, busy }: { job: string; busy: boolean }) {
  const [step, setStep] = useState<Step | null>(null),
    [secs, setSecs] = useState(0);
  useEffect(() => {
    let off: (() => void) | undefined,
      gone = false;
    listen<Step>("progress", (e) => {
      if (e.payload.job === job) setStep(e.payload);
    }).then((f) => (gone ? f() : (off = f)));
    return () => {
      gone = true;
      off?.();
    };
  }, [job]);
  useEffect(() => {
    if (!busy) return;
    setStep(null);
    setSecs(0);
    const t = setInterval(() => setSecs((s) => s + 1), 1000);
    return () => clearInterval(t);
  }, [busy]);
  if (!busy) return null;
  const time = `${Math.floor(secs / 60)}:${String(secs % 60).padStart(2, "0")}`;
  return (
    <div className="progress">
      <div
        className="track"
        role="progressbar"
        aria-label={step ? step.label : "Working"}
      >
        {step ? (
          <>
            <i
              className="done"
              style={{ width: `${((step.n - 1) / step.of) * 100}%` }}
            />
            <i
              className="active"
              style={{
                left: `${((step.n - 1) / step.of) * 100}%`,
                width: `${100 / step.of}%`,
              }}
            />
          </>
        ) : (
          <i className="active wide" />
        )}
      </div>
      <small>
        {step ? `Step ${step.n} of ${step.of} · ${step.label}` : "Working…"} ·{" "}
        {time}
      </small>
    </div>
  );
}
