import { useState, useEffect } from "react";
import { Copy, Check } from "lucide-react";

export function OutputBox({ text }: { text: string }) {
  const [copied, setCopied] = useState(false);
  useEffect(() => {
    if (!copied) return;
    const t = setTimeout(() => setCopied(false), 1500);
    return () => clearTimeout(t);
  }, [copied]);
  async function copy() {
    try {
      await navigator.clipboard.writeText(text);
    } catch {
      const ta = document.createElement("textarea");
      ta.value = text;
      ta.style.position = "fixed";
      ta.style.opacity = "0";
      document.body.appendChild(ta);
      ta.select();
      document.execCommand("copy");
      ta.remove();
    }
    setCopied(true);
  }
  return (
    <div className="outBox">
      <button
        type="button"
        className="copyBtn"
        onClick={copy}
        title={copied ? "Copied" : "Copy result"}
        aria-label={copied ? "Copied" : "Copy result"}
      >
        {copied ? <Check size={14} /> : <Copy size={14} />}
      </button>
      <pre>{text}</pre>
    </div>
  );
}
/** A popup that asks before something risky runs. Escape or a click outside cancels. */
