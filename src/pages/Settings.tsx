import { useEffect, useState } from "react";
import { checkRunningApps, getSettings, saveSettings } from "../api/client";
import { FolderPickerModal } from "../components/FolderPickerModal";
import type { AppSettings, RunningAppsCheck } from "../types";

type PathOverrideKey =
  | "lmstudio_path_override"
  | "hf_cache_path_override"
  | "omlx_path_override"
  | "ollama_models_override"
  | "jan_data_override"
  | "mlx_serve_path_override";

const PATH_FIELDS: {
  id: PathOverrideKey;
  label: string;
  placeholder: string;
}[] = [
  {
    id: "lmstudio_path_override",
    label: "LM Studio",
    placeholder: "~/.lmstudio",
  },
  {
    id: "hf_cache_path_override",
    label: "Hugging Face cache",
    placeholder: "~/.cache/huggingface/hub",
  },
  {
    id: "omlx_path_override",
    label: "oMLX models",
    placeholder: "~/.omlx/models",
  },
  {
    id: "mlx_serve_path_override",
    label: "mlx-serve models",
    placeholder: "~/.mlx-serve/models",
  },
  {
    id: "ollama_models_override",
    label: "Ollama models",
    placeholder: "~/.ollama/models",
  },
  {
    id: "jan_data_override",
    label: "Jan data folder",
    placeholder: "~/Library/Application Support/Jan/data",
  },
];

const RUNNING_APPS: {
  key: keyof RunningAppsCheck;
  label: string;
}[] = [
  { key: "lmstudio_running", label: "LM Studio" },
  { key: "huggingface_running", label: "Hugging Face" },
  { key: "omlx_running", label: "oMLX" },
  { key: "mlx_serve_running", label: "mlx-serve" },
  { key: "ollama_running", label: "Ollama" },
  { key: "jan_running", label: "Jan" },
];

export function SettingsPage() {
  const [settings, setSettings] = useState<AppSettings | null>(null);
  const [apps, setApps] = useState<RunningAppsCheck | null>(null);
  const [newCustomDir, setNewCustomDir] = useState("");
  const [showFolderPicker, setShowFolderPicker] = useState(false);
  const [saved, setSaved] = useState(false);
  const [error, setError] = useState<string | null>(null);
  const [saving, setSaving] = useState(false);

  useEffect(() => {
    getSettings()
      .then((s) =>
        setSettings({
          ...s,
          custom_model_dirs: s.custom_model_dirs ?? [],
        })
      )
      .catch((e) => setError(String(e)));
    checkRunningApps().then(setApps).catch(() => {});
  }, []);

  const handleSave = async () => {
    if (!settings) return;
    setSaving(true);
    try {
      await saveSettings(settings);
      setError(null);
      setSaved(true);
      setTimeout(() => setSaved(false), 2000);
    } catch (e) {
      setError(String(e));
    } finally {
      setSaving(false);
    }
  };

  const updatePath = (id: PathOverrideKey, value: string) => {
    if (!settings) return;
    setSettings({ ...settings, [id]: value || null });
  };

  const addCustomDir = (raw: string) => {
    if (!settings) return;
    const trimmed = raw.trim();
    if (!trimmed) return;
    if (settings.custom_model_dirs.includes(trimmed)) {
      setNewCustomDir("");
      return;
    }
    setSettings({
      ...settings,
      custom_model_dirs: [...settings.custom_model_dirs, trimmed],
    });
    setNewCustomDir("");
  };

  const removeCustomDir = (dir: string) => {
    if (!settings) return;
    setSettings({
      ...settings,
      custom_model_dirs: settings.custom_model_dirs.filter((d) => d !== dir),
    });
  };

  const browseCustomDir = () => {
    setShowFolderPicker(true);
  };

  if (!settings) return <div className="loading">Loading settings...</div>;

  return (
    <div className="page settings-page">
      <header className="settings-header">
        <div>
          <h2>Settings</h2>
          <p className="muted settings-lead">
            Configure where models are discovered and how backups behave.
          </p>
        </div>
        <button type="button" onClick={handleSave} disabled={saving}>
          {saving ? "Saving…" : "Save settings"}
        </button>
      </header>

      {error && <div className="error">{error}</div>}
      {saved && <div className="success">Settings saved.</div>}

      <div className="settings-grid">
        <div className="settings-main">
          <section className="settings-card">
            <div className="settings-card-head">
              <h3>Source paths</h3>
              <p className="muted">
                Leave blank to use each provider&apos;s default location. Set a path only if you
                moved model storage elsewhere (<code>~</code> is supported).
              </p>
            </div>
            <div className="settings-path-list">
              {PATH_FIELDS.map((field) => (
                <div className="form-field" key={field.id}>
                  <label htmlFor={`settings-${field.id}`}>{field.label}</label>
                  <input
                    id={`settings-${field.id}`}
                    type="text"
                    value={settings[field.id] ?? ""}
                    onChange={(e) => updatePath(field.id, e.target.value)}
                    placeholder={field.placeholder}
                    spellCheck={false}
                  />
                </div>
              ))}
            </div>
          </section>

          <section className="settings-card" style={{ marginTop: "1rem" }}>
            <div className="settings-card-head">
              <h3>Custom model folders</h3>
              <p className="muted">
                Add any extra directories containing GGUF, SafeTensors, MLX, or ONNX models (e.g.{" "}
                <code>~/models</code>, <code>~/Library/Caches/llama.cpp</code>,{" "}
                <code>~/.cache/modelscope/hub</code>). Click <strong>Save settings</strong> and
                then <strong>Rescan local</strong>.
              </p>
            </div>
            <div className="custom-dir-add">
              <input
                type="text"
                value={newCustomDir}
                onChange={(e) => setNewCustomDir(e.target.value)}
                onKeyDown={(e) => {
                  if (e.key === "Enter") {
                    e.preventDefault();
                    addCustomDir(newCustomDir);
                  }
                }}
                placeholder="~/models"
                spellCheck={false}
              />
              <button
                type="button"
                className="secondary"
                onClick={() => addCustomDir(newCustomDir)}
                disabled={!newCustomDir.trim()}
              >
                Add
              </button>
              <button type="button" className="secondary" onClick={browseCustomDir}>
                Browse…
              </button>
            </div>
            {settings.custom_model_dirs.length > 0 && (
              <ul className="custom-dirs-list">
                {settings.custom_model_dirs.map((dir) => (
                  <li key={dir} className="custom-dir-item">
                    <code title={dir}>{dir}</code>
                    <button
                      type="button"
                      className="secondary"
                      onClick={() => removeCustomDir(dir)}
                    >
                      Remove
                    </button>
                  </li>
                ))}
              </ul>
            )}
          </section>
        </div>

        <div className="settings-side">
          <section className="settings-card">
            <div className="settings-card-head">
              <h3>Backup options</h3>
            </div>
            <div className="settings-options">
              <label className="settings-option">
                <input
                  type="checkbox"
                  checked={settings.verify_hashes}
                  onChange={(e) =>
                    setSettings({ ...settings, verify_hashes: e.target.checked })
                  }
                />
                <span>
                  <strong>Verify backup hashes</strong>
                  <span className="muted settings-option-desc">
                    Compute SHA-256 inline while copying manifests.
                  </span>
                </span>
              </label>
              <label className="settings-option">
                <input
                  type="checkbox"
                  checked={settings.warn_if_app_running}
                  onChange={(e) =>
                    setSettings({ ...settings, warn_if_app_running: e.target.checked })
                  }
                />
                <span>
                  <strong>Block destructive ops while apps run</strong>
                  <span className="muted settings-option-desc">
                    Prevent delete and offload when the model&apos;s provider app is open.
                  </span>
                </span>
              </label>
            </div>
          </section>

          {apps && (
            <section className="settings-card">
              <div className="settings-card-head">
                <h3>Running apps</h3>
                <p className="muted">Detected provider processes on this machine.</p>
              </div>
              <ul className="app-status-list">
                {RUNNING_APPS.map(({ key, label }) => {
                  const running = apps[key];
                  return (
                    <li key={key}>
                      <span>{label}</span>
                      <span
                        className={`app-status-pill ${running ? "running" : "idle"}`}
                        aria-label={running ? "Running" : "Not running"}
                      >
                        {running ? "Running" : "Not running"}
                      </span>
                    </li>
                  );
                })}
              </ul>
            </section>
          )}
        </div>
      </div>

      {showFolderPicker && (
        <FolderPickerModal
          title="Select custom model folder"
          onSelect={(selected) => addCustomDir(selected)}
          onClose={() => setShowFolderPicker(false)}
        />
      )}
    </div>
  );
}
