/**
 * Frosted Apple-craft in-app software update dialog:
 * - Displays version transition, release notes, and automatic pre-update backup notice
 * - Streams download progress with byte counters and cancellation
 * - Shows integrity verification result and triggers graceful native installer handoff
 */

import { useEffect, useState } from "react";
import type {
  DownloadedUpdateData,
  ReleaseInfoData,
  UpdateProgressEvent,
} from "../types";
import { StatusPill } from "./Primitives";

interface UpdateModalProps {
  currentVersion: string;
  release: ReleaseInfoData;
  busy: boolean;
  progress: UpdateProgressEvent | null;
  downloaded: DownloadedUpdateData | null;
  errorText: string;
  onStartDownload: () => void;
  onCancelDownload: () => void;
  onInstallNow: () => Promise<void> | void;
  onSkipVersion: () => void;
  onOpenReleasePage: (url: string) => void;
  onClose: () => void;
}

function formatBytes(bytes?: number | null): string {
  if (!bytes || bytes <= 0) return "";
  if (bytes < 1024) return `${bytes} B`;
  if (bytes < 1024 * 1024) return `${(bytes / 1024).toFixed(1)} KB`;
  return `${(bytes / (1024 * 1024)).toFixed(1)} MB`;
}

function formatPublishedDate(iso: string): string {
  if (!iso) return "";
  const d = new Date(iso);
  if (Number.isNaN(d.getTime())) return iso.slice(0, 10);
  const pad = (n: number) => String(n).padStart(2, "0");
  return `${d.getFullYear()}-${pad(d.getMonth() + 1)}-${pad(d.getDate())}`;
}

export function UpdateModal({
  currentVersion,
  release,
  busy,
  progress,
  downloaded,
  errorText,
  onStartDownload,
  onCancelDownload,
  onInstallNow,
  onSkipVersion,
  onOpenReleasePage,
  onClose,
}: UpdateModalProps) {
  const [installing, setInstalling] = useState(false);

  // If launching installer reports an error, immediately unlock Retry / Close buttons!
  useEffect(() => {
    if (errorText) {
      setInstalling(false);
    }
  }, [errorText]);

  const sizeLabel = formatBytes(release.size_bytes);
  const dateLabel = formatPublishedDate(release.published_at);
  const metaParts = [
    `v${currentVersion} → v${release.version}`,
    dateLabel,
    sizeLabel,
  ].filter(Boolean);
  const signatureMissing = release.signature_verified === false;

  const handleInstall = async () => {
    setInstalling(true);
    try {
      await onInstallNow();
    } finally {
      setInstalling(false);
    }
  };

  return (
    <div
      className="rh-modal-backdrop is-top"
      role="dialog"
      aria-modal="true"
      aria-label="软件更新"
      onClick={(e) => {
        if (e.target === e.currentTarget && !busy && !installing) onClose();
      }}
    >
      <div className="rh-modal-card rh-update-modal">
        <div className="rh-modal-head">
          <div>
            <h3 className="rh-modal-title">发现新版本 v{release.version}</h3>
            <div className="rh-card-caption">{metaParts.join(" · ")}</div>
          </div>
          {!busy && !installing && (
            <button type="button" className="rh-btn is-sm" onClick={onClose}>
              关闭
            </button>
          )}
        </div>

        <div className="rh-card-body">
          <div className="rh-update-notes">
            {release.notes.trim() ? (
              release.notes.split("\n").map((line, idx) => (
                <div key={idx} className="rh-update-note-line">
                  {line || "\u00A0"}
                </div>
              ))
            ) : (
              <div className="rh-card-caption">
                本次更新包含功能改进与稳定性修复，建议升级到最新版本。
              </div>
            )}
          </div>

          {!busy && !downloaded && (
            <div className="rh-flow-box">
              {signatureMissing
                ? "当前发布源未附带覆盖本平台安装包的官方数字签名，出于安全原因已禁用应用内自动下载；请点击左下角前往官方发布页核对后手动下载。"
                : "升级前将自动备份你的全部遥控器配置、照片与按键初始报文到本机 backups 目录，并通过官方发布者数字签名与 SHA-256 校验。"}
            </div>
          )}

          {busy && progress && (
            <div className="rh-update-progress-box">
              <div className="rh-field-inline">
                <span className="rh-setting-title">{progress.message}</span>
                <span className="rh-card-caption" style={{ fontVariantNumeric: "tabular-nums" }}>
                  {progress.total_bytes
                    ? `${formatBytes(progress.downloaded_bytes)} / ${formatBytes(progress.total_bytes)} · ${progress.percent}%`
                    : progress.downloaded_bytes > 0
                      ? formatBytes(progress.downloaded_bytes)
                      : ""}
                </span>
              </div>
              <div
                className="rh-meter-track"
                role="progressbar"
                aria-label="更新下载进度"
                aria-valuenow={progress.percent}
                aria-valuemin={0}
                aria-valuemax={100}
              >
                <div
                  className="rh-meter-fill is-live"
                  style={{ width: `${Math.max(4, progress.percent)}%` }}
                />
              </div>
            </div>
          )}

          {downloaded && !busy && (
            <div className="rh-update-ready-box">
              <div className="rh-field-inline">
                <StatusPill
                  tone={
                    downloaded.sha256_verified && downloaded.signature_verified !== false
                      ? "ok"
                      : "warn"
                  }
                >
                  {downloaded.sha256_verified && downloaded.signature_verified !== false
                    ? "发布者签名与 SHA-256 校验通过"
                    : "未通过完整校验"}
                </StatusPill>
                <span className="rh-card-caption">{formatBytes(downloaded.size_bytes)}</span>
              </div>
              {downloaded.backup_path && (
                <div className="rh-card-caption">
                  ✓ 升级前配置已自动备份，升级如有异常可随时一键导入恢复。
                </div>
              )}
              <div className="rh-field-stack">
                <span className="rh-field-label">安装包指纹（SHA-256）</span>
                <code className="rh-mono" style={{ fontSize: 11, wordBreak: "break-all" }}>
                  {downloaded.sha256}
                </code>
              </div>
              <div className="rh-card-caption">
                点击「立即安装并退出」后，本程序将安全释放遥控器并启动官方安装向导完成更新。
              </div>
            </div>
          )}

          {errorText && (
            <div className="rh-update-error" role="alert">
              {errorText}
            </div>
          )}

          <div className="rh-modal-footer">
            {release.release_url && !busy && !installing ? (
              <button
                type="button"
                className="rh-link-btn"
                onClick={() => onOpenReleasePage(release.release_url)}
              >
                在浏览器打开发布页
              </button>
            ) : (
              <span />
            )}

            <div className="rh-modal-footer-right">
              {busy ? (
                <button type="button" className="rh-btn" onClick={onCancelDownload}>
                  取消下载
                </button>
              ) : downloaded ? (
                <>
                  <button
                    type="button"
                    className="rh-btn"
                    disabled={installing}
                    onClick={onClose}
                  >
                    稍后安装
                  </button>
                  <button
                    type="button"
                    className="rh-btn is-primary"
                    disabled={installing}
                    onClick={() => void handleInstall()}
                  >
                    {installing ? "正在启动安装向导…" : "立即安装并退出"}
                  </button>
                </>
              ) : (
                <>
                  <button type="button" className="rh-btn is-quiet" onClick={onSkipVersion}>
                    忽略此版本
                  </button>
                  <button type="button" className="rh-btn" onClick={onClose}>
                    稍后再说
                  </button>
                  {signatureMissing ? (
                    <button
                      type="button"
                      className="rh-btn is-primary"
                      onClick={() => onOpenReleasePage(release.release_url)}
                    >
                      前往发布页手动下载
                    </button>
                  ) : (
                    <button type="button" className="rh-btn is-primary" onClick={onStartDownload}>
                      立即下载并升级
                    </button>
                  )}
                </>
              )}
            </div>
          </div>
        </div>
      </div>
    </div>
  );
}
