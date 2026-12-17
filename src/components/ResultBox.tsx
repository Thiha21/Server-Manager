export type Res = { ok: boolean; title: string; text: string };
export const good = (title: string, text = ""): Res => ({
  ok: true,
  title,
  text,
});
export const bad = (title: string, e: unknown): Res => ({
  ok: false,
  title,
  text: String(e),
});
/** Short outcome of a build or deploy: success or failure, and the reason. */
export function ResultBox({ r }: { r: Res | null }) {
  if (!r) return null;
  let text = r.text.replace(/^✔ /, "").trim();
  if (!r.ok && text.toLowerCase().startsWith(r.title.toLowerCase() + ".")) {
    text = text.slice(r.title.length + 1).trim();
  }
  return (
    <div
      className={r.ok ? "result ok" : "result bad"}
      role={r.ok ? "status" : "alert"}
    >
      <strong>{r.title}</strong>
      {text && <pre>{text}</pre>}
    </div>
  );
}
