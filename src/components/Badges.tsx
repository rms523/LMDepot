import { formatBytes } from "../api/client";

interface Props {
  pct: number;
  label?: string;
}

export function ProgressBar({ pct, label }: Props) {
  const clamped = Math.min(100, Math.max(0, pct));
  return (
    <div className="progress-wrap">
      {label && <div className="progress-label">{label}</div>}
      <div className="progress-track">
        <div className="progress-fill" style={{ width: `${clamped}%` }} />
      </div>
      <div className="progress-pct">{clamped.toFixed(1)}%</div>
    </div>
  );
}

export function SizeBadge({ bytes }: { bytes: number }) {
  return <span className="badge">{formatBytes(bytes)}</span>;
}

const SOURCE_LABELS: Record<string, string> = {
  lmstudio: "LM Studio",
  huggingface: "Hugging Face",
  unsloth: "Hugging Face",
  omlx: "oMLX",
  ollama: "Ollama",
  jan: "Jan",
  mlx_serve: "mlx-serve",
  custom: "Custom",
};

export function SourceBadge({ source }: { source: string }) {
  const label = SOURCE_LABELS[source] ?? source;
  return <span className={`badge source-${source}`}>{label}</span>;
}

export function StatusBadge({ status }: { status: string }) {
  const label =
    status === "in_progress"
      ? "in progress"
      : status.replace(/_/g, " ");
  return <span className={`badge status-${status}`}>{label}</span>;
}
