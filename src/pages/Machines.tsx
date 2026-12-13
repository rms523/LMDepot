import { useCallback, useEffect, useState } from "react";
import {
  addMachine,
  formatDate,
  listMachines,
  removeMachine,
  scanMachine,
  testMachine,
} from "../api/client";
import { StatusBadge } from "../components/Badges";
import type { MachineRecord } from "../types";

export function MachinesPage() {
  const [machines, setMachines] = useState<MachineRecord[]>([]);
  const [name, setName] = useState("");
  const [endpointUrl, setEndpointUrl] = useState("");
  const [authToken, setAuthToken] = useState("");
  const [loading, setLoading] = useState(true);
  const [busyId, setBusyId] = useState<string | null>(null);
  const [adding, setAdding] = useState(false);
  const [error, setError] = useState<string | null>(null);
  const [success, setSuccess] = useState<string | null>(null);

  const load = useCallback(async () => {
    setLoading(true);
    try {
      setMachines(await listMachines());
      setError(null);
    } catch (e) {
      setError(String(e));
    } finally {
      setLoading(false);
    }
  }, []);

  useEffect(() => {
    load();
  }, [load]);

  const handleAdd = async () => {
    if (!name.trim() || !endpointUrl.trim()) {
      setError("Machine name and endpoint URL are required");
      return;
    }
    setAdding(true);
    setError(null);
    setSuccess(null);
    try {
      const added = await addMachine(name.trim(), endpointUrl.trim(), authToken.trim() || undefined);
      setName("");
      setEndpointUrl("");
      setAuthToken("");
      setSuccess(
        added.is_online
          ? `Added "${added.name}" (online — ${added.os ?? "unknown"}/${added.arch ?? ""})`
          : `Added "${added.name}" (currently unreachable; check endpoint or token)`
      );
      await load();
    } catch (e) {
      setError(String(e));
    } finally {
      setAdding(false);
    }
  };

  const handleTest = async (m: MachineRecord) => {
    setBusyId(m.id);
    setError(null);
    setSuccess(null);
    try {
      const h = await testMachine(m.id);
      setSuccess(`${m.name} is online (${h.hostname} · ${h.os}/${h.arch} · v${h.version})`);
      await load();
    } catch (e) {
      setError(`${m.name}: ${String(e)}`);
      await load();
    } finally {
      setBusyId(null);
    }
  };

  const handleScan = async (m: MachineRecord) => {
    setBusyId(m.id);
    setError(null);
    setSuccess(null);
    try {
      const found = await scanMachine(m.id);
      setSuccess(`Scanned ${m.name}: discovered ${found.length} model(s)`);
      await load();
    } catch (e) {
      setError(`${m.name}: ${String(e)}`);
      await load();
    } finally {
      setBusyId(null);
    }
  };

  const handleRemove = async (m: MachineRecord) => {
    if (!confirm(`Remove "${m.name}" and its cached remote models from this list?`)) {
      return;
    }
    try {
      await removeMachine(m.id);
      await load();
    } catch (e) {
      setError(String(e));
    }
  };

  return (
    <div className="page">
      <h2>Machines</h2>
      <p className="muted">
        Connect other macOS, Linux (Proxmox / Docker), or Windows machines running{" "}
        <code>lmdepot</code> on your LAN or Tailscale to scan and track all your AI models in one
        place.
      </p>

      <section className="section">
        <h3>Add remote machine</h3>
        <div className="drive-form">
          <div className="form-field">
            <label htmlFor="machine-name">Name</label>
            <input
              id="machine-name"
              type="text"
              value={name}
              onChange={(e) => setName(e.target.value)}
              placeholder="e.g. Proxmox Linux Rig"
            />
          </div>

          <div className="form-field">
            <label htmlFor="machine-endpoint">Endpoint URL</label>
            <input
              id="machine-endpoint"
              type="text"
              value={endpointUrl}
              onChange={(e) => setEndpointUrl(e.target.value)}
              placeholder="http://192.168.1.50:7842"
              spellCheck={false}
            />
          </div>

          <div className="form-field">
            <label htmlFor="machine-token">Auth token (optional)</label>
            <input
              id="machine-token"
              type="password"
              value={authToken}
              onChange={(e) => setAuthToken(e.target.value)}
              placeholder="Leave blank if LMDEPOT_TOKEN is not set"
              spellCheck={false}
            />
          </div>

          <div className="form-field form-field-submit">
            <button type="button" onClick={handleAdd} disabled={adding}>
              {adding ? "Adding..." : "Add machine"}
            </button>
          </div>
        </div>
      </section>

      {error && <div className="error">{error}</div>}
      {success && <div className="success">{success}</div>}

      <section className="section">
        <h3>Connected machines</h3>
        {loading ? (
          <div className="loading">Loading machines...</div>
        ) : machines.length === 0 ? (
          <div className="empty">
            <p>No remote machines configured yet.</p>
            <p className="muted">
              Start <code>lmdepot --host 0.0.0.0 --port 7842</code> (or{" "}
              <code>docker compose up -d</code>) on your Proxmox Linux / Windows / macOS host, then
              add its LAN URL above.
            </p>
          </div>
        ) : (
          <table className="data-table">
            <thead>
              <tr>
                <th>Name</th>
                <th>Endpoint</th>
                <th>Platform</th>
                <th>Status</th>
                <th>Last seen</th>
                <th>Actions</th>
              </tr>
            </thead>
            <tbody>
              {machines.map((m) => (
                <tr key={m.id}>
                  <td>{m.name}</td>
                  <td>
                    <code className="path-code">{m.endpoint_url}</code>
                  </td>
                  <td className="muted">
                    {m.os ? `${m.os}${m.arch ? `/${m.arch}` : ""}` : "—"}
                  </td>
                  <td>
                    <StatusBadge status={m.is_online ? "backed_up" : "missing"} />
                  </td>
                  <td className="muted">{formatDate(m.last_seen_at)}</td>
                  <td>
                    <div className="row-actions">
                      <button
                        className="small"
                        disabled={busyId === m.id}
                        onClick={() => handleScan(m)}
                      >
                        {busyId === m.id ? "Scanning..." : "Scan"}
                      </button>
                      <button
                        className="small secondary"
                        disabled={busyId === m.id}
                        onClick={() => handleTest(m)}
                      >
                        Test
                      </button>
                      <button
                        className="danger small"
                        disabled={busyId === m.id}
                        onClick={() => handleRemove(m)}
                      >
                        Remove
                      </button>
                    </div>
                  </td>
                </tr>
              ))}
            </tbody>
          </table>
        )}
      </section>
    </div>
  );
}
