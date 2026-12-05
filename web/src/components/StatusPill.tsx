import React from 'react';
import type { DriftState, LintStatus, RiskGrade } from '../api/types';

type Tone = 'synced' | 'warn' | 'modified' | 'danger' | 'neutral';

const TONE_DOT: Record<Tone, string> = {
  synced: 'bg-[var(--status-synced)]',
  warn: 'bg-[var(--status-warn)]',
  modified: 'bg-[var(--status-modified)]',
  danger: 'bg-[var(--status-danger)]',
  neutral: 'bg-[var(--text-muted)]',
};

const TONE_TEXT: Record<Tone, string> = {
  synced: 'text-[var(--status-synced)]',
  warn: 'text-[var(--status-warn)]',
  modified: 'text-[var(--status-modified)]',
  danger: 'text-[var(--status-danger)]',
  neutral: 'text-[var(--text-muted)]',
};

export function driftTone(state: DriftState): Tone {
  switch (state) {
    case 'synced':
      return 'synced';
    case 'pending':
    case 'vault_ahead':
    case 'missing':
      return 'warn';
    case 'target_modified':
      return 'modified';
    case 'conflict':
      return 'danger';
  }
}

export function riskTone(grade: RiskGrade): Tone {
  switch (grade) {
    case 'clean':
      return 'synced';
    case 'low':
      return 'neutral';
    case 'medium':
      return 'warn';
    case 'high':
    case 'critical':
      return 'danger';
  }
}

export function lintTone(status: LintStatus | 'info' | 'error'): Tone {
  switch (status) {
    case 'clean':
      return 'synced';
    case 'info':
      return 'neutral';
    case 'warn':
      return 'warn';
    case 'error':
      return 'danger';
  }
}

export const StatusPill: React.FC<{
  label: string;
  tone: Tone;
  mono?: boolean;
}> = ({ label, tone, mono = true }) => (
  <span
    className={`inline-flex items-center gap-1.5 px-2 py-0.5 rounded-[4px] border border-[var(--border-hairline)] bg-[var(--bg-subtle)] text-[11px] leading-4 ${
      mono ? 'font-mono tabular-nums' : ''
    } ${TONE_TEXT[tone]}`}
  >
    <span className={`w-1.5 h-1.5 rounded-full shrink-0 ${TONE_DOT[tone]}`} aria-hidden="true" />
    <span>{label}</span>
  </span>
);

export const StatusDot: React.FC<{ tone: Tone; title?: string }> = ({ tone, title }) => (
  <span
    className={`inline-block w-2 h-2 rounded-full shrink-0 ${TONE_DOT[tone]}`}
    title={title}
    aria-label={title}
  />
);
