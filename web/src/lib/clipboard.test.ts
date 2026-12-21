// @vitest-environment happy-dom
import { afterEach, describe, expect, test, vi } from 'vitest';
import { copyToClipboard } from './clipboard';

describe('copyToClipboard', () => {
  const originalClipboard = navigator.clipboard;
  const originalExecCommand = document.execCommand;

  afterEach(() => {
    Object.defineProperty(navigator, 'clipboard', {
      configurable: true,
      value: originalClipboard,
    });
    document.execCommand = originalExecCommand;
    document.body.innerHTML = '';
    vi.restoreAllMocks();
  });

  test('uses navigator.clipboard.writeText when available', async () => {
    const writeText = vi.fn().mockResolvedValue(undefined);
    Object.defineProperty(navigator, 'clipboard', {
      configurable: true,
      value: { writeText },
    });

    await copyToClipboard('http://192.168.5.1:3100/d/test.mp4');

    expect(writeText).toHaveBeenCalledWith('http://192.168.5.1:3100/d/test.mp4');
  });

  test('falls back to document.execCommand when navigator.clipboard is unavailable', async () => {
    Object.defineProperty(navigator, 'clipboard', {
      configurable: true,
      value: undefined,
    });

    let capturedValue = '';
    document.execCommand = vi.fn((cmd: string) => {
      if (cmd === 'copy') {
        const textarea = document.body.querySelector('textarea');
        capturedValue = textarea?.value ?? '';
        return true;
      }
      return false;
    });

    await copyToClipboard('http://192.168.5.1:3100/d/movie.mp4?media_file_id=4765');

    expect(document.execCommand).toHaveBeenCalledWith('copy');
    expect(capturedValue).toBe('http://192.168.5.1:3100/d/movie.mp4?media_file_id=4765');
    expect(document.body.querySelector('textarea')).toBeNull();
  });

  test('falls back to execCommand inside active dialog host when clipboard.writeText rejects', async () => {
    const writeText = vi.fn().mockRejectedValue(new DOMException('NotAllowedError'));
    Object.defineProperty(navigator, 'clipboard', {
      configurable: true,
      value: { writeText },
    });

    const dialog = document.createElement('div');
    dialog.className = 'drawer';
    dialog.setAttribute('role', 'dialog');
    const btn = document.createElement('button');
    dialog.appendChild(btn);
    document.body.appendChild(dialog);
    btn.focus();

    let hostWasDialog = false;
    document.execCommand = vi.fn(() => {
      hostWasDialog = dialog.querySelector('textarea') !== null;
      return true;
    });

    await copyToClipboard('https://example.com/share');

    expect(writeText).toHaveBeenCalledTimes(1);
    expect(hostWasDialog).toBe(true);
    expect(dialog.querySelector('textarea')).toBeNull();
  });

  test('throws when both clipboard API and execCommand fail', async () => {
    Object.defineProperty(navigator, 'clipboard', {
      configurable: true,
      value: undefined,
    });
    document.execCommand = vi.fn(() => false);

    await expect(copyToClipboard('http://192.168.5.1:3100/d/test.mp4')).rejects.toThrow(
      'Clipboard copy failed',
    );
  });

  test('rejects empty text', async () => {
    await expect(copyToClipboard('')).rejects.toThrow('Nothing to copy');
  });
});
