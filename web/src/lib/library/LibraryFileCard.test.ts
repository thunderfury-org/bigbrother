// @vitest-environment happy-dom
import { fireEvent, render, screen, waitFor } from '@testing-library/svelte';
import { afterEach, describe, expect, test, vi } from 'vitest';
import type { LibraryFileDetailView } from '../api';
import LibraryFileCard from './LibraryFileCard.svelte';

const SAMPLE_FILE: LibraryFileDetailView = {
  library_file_id: 4765,
  drive_file_id: 9001,
  drive_id: 'quark-main',
  drive_name: '夸克网盘',
  provider: 'quark',
  file_role: 'video',
  file_name: '悬案解码.2025.S01E01.mp4',
  extension: 'mp4',
  remote_file_id: 'fid-4765',
  remote_path: '/library/电视剧/欧美/悬案解码 (2025) {tmdb-245703}/Season 01/悬案解码.2025.S01E01.mp4',
  logical_rel_path: '电视剧/欧美/悬案解码 (2025) {tmdb-245703}/Season 01/悬案解码.2025.S01E01.mp4',
  strm_rel_path: '电视剧/欧美/悬案解码 (2025) {tmdb-245703}/Season 01/悬案解码.2025.S01E01.strm',
  playback_url: 'http://192.168.5.1:3100/d/悬案解码.2025.S01E01.mp4?media_file_id=4765',
  size: 1288490188,
  sync_state: 'active',
  resolution: '2160p',
  quality: null,
  video_codec: 'HEVC',
  audio_codec: null,
  hdr: null,
  release_group: null,
  subtitle_lang: null,
  shadowed_files: [],
};

describe('LibraryFileCard copy link', () => {
  const originalClipboard = navigator.clipboard;
  const originalExecCommand = document.execCommand;

  afterEach(() => {
    Object.defineProperty(navigator, 'clipboard', {
      configurable: true,
      value: originalClipboard,
    });
    document.execCommand = originalExecCommand;
    vi.restoreAllMocks();
  });

  test('copies playback url via execCommand fallback when navigator.clipboard is unavailable', async () => {
    Object.defineProperty(navigator, 'clipboard', {
      configurable: true,
      value: undefined,
    });

    let copiedText = '';
    document.execCommand = vi.fn((cmd: string) => {
      if (cmd === 'copy') {
        copiedText = document.querySelector('textarea')?.value ?? '';
        return true;
      }
      return false;
    });

    render(LibraryFileCard, {
      props: {
        file: SAMPLE_FILE,
        onDeleteShadowed: vi.fn(),
      },
    });

    await fireEvent.click(screen.getByRole('button', { name: '复制链接' }));

    await waitFor(() => {
      expect(copiedText).toBe(SAMPLE_FILE.playback_url);
      expect(screen.getByText('已复制')).toBeTruthy();
    });
  });

  test('does not mark as copied when clipboard copy fails', async () => {
    Object.defineProperty(navigator, 'clipboard', {
      configurable: true,
      value: undefined,
    });
    document.execCommand = vi.fn(() => false);

    render(LibraryFileCard, {
      props: {
        file: SAMPLE_FILE,
        onDeleteShadowed: vi.fn(),
      },
    });

    await fireEvent.click(screen.getByRole('button', { name: '复制链接' }));

    await waitFor(() => {
      expect(document.execCommand).toHaveBeenCalledWith('copy');
    });
    expect(screen.queryByText('已复制')).toBeNull();
    expect(screen.getByText('复制链接')).toBeTruthy();
  });
});
