// @vitest-environment happy-dom
import { render } from '@testing-library/svelte';
import { createRawSnippet } from 'svelte';
import { describe, expect, test } from 'vitest';
import TextTooltip from './TextTooltip.svelte';

const label = createRawSnippet(() => ({
  render: () => '<span class="label">完整标题</span>',
}));

describe('TextTooltip', () => {
  test('renders a non-interactive span trigger instead of a button', () => {
    const { container } = render(TextTooltip, {
      props: { text: '完整标题', class: 'cell-title', children: label },
    });

    const trigger = container.querySelector('[data-tooltip-trigger]');
    expect(trigger).not.toBeNull();
    expect(trigger?.tagName).toBe('SPAN');
    // No native button chrome and no extra tab stop inside callers' buttons / links.
    expect(trigger?.hasAttribute('type')).toBe(false);
    expect(trigger?.hasAttribute('tabindex')).toBe(false);
    expect(container.querySelector('button')).toBeNull();

    expect(trigger?.classList.contains('ui-tooltip-trigger')).toBe(true);
    expect(trigger?.classList.contains('cell-title')).toBe(true);
    expect(trigger?.querySelector('.label')?.textContent).toBe('完整标题');
  });

  test('falls back to a plain span when there is no tooltip text', () => {
    const { container } = render(TextTooltip, {
      props: { text: '   ', class: 'cell-title', children: label },
    });

    expect(container.querySelector('[data-tooltip-trigger]')).toBeNull();
    const fallback = container.querySelector('span.cell-title');
    expect(fallback?.querySelector('.label')?.textContent).toBe('完整标题');
  });
});
