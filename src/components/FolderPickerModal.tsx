import { useCallback, useEffect, useState } from "react";
import { listFsDirectory } from "../api/client";
import type { FsListResponse } from "../types";

interface Props {
  title?: string;
  initialPath?: string;
  onSelect: (path: string) => void;
  onClose: () => void;
}

export function FolderPickerModal({ title = "Select folder", initialPath, onSelect, onClose }: Props) {
  const [listing, setListing] = useState<FsListResponse | null>(null);
  const [pathInput, setPathInput] = useState(initialPath ?? "");
  const [loading, setLoading] = useState(true);
  const [error, setError] = useState<string | null>(null);

  const loadDir = useCallback(async (target?: string) => {
    setLoading(true);
    setError(null);
    try {
      const res = await listFsDirectory(target);
      setListing(res);
      setPathInput(res.current_path);
    } catch (e) {
      setError(String(e));
    } finally {
      setLoading(false);
    }
  }, []);

  useEffect(() => {
    loadDir(initialPath || undefined);
  }, [initialPath, loadDir]);

  return (
    <div className="modal-overlay" onClick={onClose}>
      <div className="modal folder-picker-modal" onClick={(e) => e.stopPropagation()}>
        <h3>{title}</h3>
        <div className="folder-picker-bar">
          <input
            type="text"
            value={pathInput}
            onChange={(e) => setPathInput(e.target.value)}
            onKeyDown={(e) => {
              if (e.key === "Enter") {
                e.preventDefault();
                loadDir(pathInput);
              }
            }}
            spellCheck={false}
          />
          <button type="button" className="secondary small" onClick={() => loadDir(pathInput)}>
            Go
          </button>
          {listing?.parent_path && (
            <button
              type="button"
              className="secondary small"
              onClick={() => loadDir(listing.parent_path!)}
            >
              ↑ Up
            </button>
          )}
        </div>

        {error && <div className="error">{error}</div>}

        <div className="folder-picker-list">
          {loading ? (
            <div className="loading">Loading folders...</div>
          ) : !listing || listing.entries.length === 0 ? (
            <div className="muted" style={{ padding: "0.75rem" }}>
              No subfolders in this directory.
            </div>
          ) : (
            listing.entries.map((entry) => (
              <button
                key={entry.path}
                type="button"
                className="folder-picker-row"
                onClick={() => loadDir(entry.path)}
              >
                <span>📁 {entry.name}</span>
              </button>
            ))
          )}
        </div>

        <div className="modal-actions">
          <button type="button" className="secondary" onClick={onClose}>
            Cancel
          </button>
          <button
            type="button"
            disabled={!listing?.current_path}
            onClick={() => {
              if (listing?.current_path) {
                onSelect(listing.current_path);
                onClose();
              }
            }}
          >
            Select this folder
          </button>
        </div>
      </div>
    </div>
  );
}
