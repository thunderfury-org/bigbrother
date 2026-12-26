// @vitest-environment happy-dom
import { render, screen } from '@testing-library/svelte';
import { describe, expect, test } from 'vitest';
import NotificationProviderFields from './NotificationProviderFields.svelte';
import { createEmptyNotificationDraft, type NotificationDraft } from './notificationDrafts';

function makeTelegramDraft(overrides?: Partial<NotificationDraft>): NotificationDraft {
  return {
    ...createEmptyNotificationDraft('telegram', []),
    ...overrides,
  };
}

describe('NotificationProviderFields (telegram)', () => {
  test('create mode renders invalid name class/error, preserves field order, and toggles dynamic hints', async () => {
    const draft = makeTelegramDraft({ use_source_bot: true });
    const { container, rerender } = render(NotificationProviderFields, {
      props: {
        draft,
        idPrefix: 'new-notify',
        fieldErrors: { name: '渠道名称不能为空', chat_id: 'Chat ID必须是整数' },
        isCreate: true,
        sourceTelegramBotConfigured: true,
      },
    });

    const nameInput = screen.getByLabelText('渠道名称');
    expect(nameInput.classList.contains('is-invalid')).toBe(true);
    expect(screen.getByText('渠道名称不能为空')).toBeTruthy();

    const reuseToggle = screen.getByRole('checkbox', { name: '复用消息源机器人凭据' });
    const chatIdInput = screen.getByLabelText('目标 Chat ID');
    expect(chatIdInput.classList.contains('is-invalid')).toBe(true);
    expect(screen.getByText('Chat ID必须是整数')).toBeTruthy();

    // Order in create mode: name -> reuse switch -> chat ID
    expect(
      Boolean(
        nameInput.compareDocumentPosition(reuseToggle) & Node.DOCUMENT_POSITION_FOLLOWING,
      ),
    ).toBe(true);
    expect(
      Boolean(
        reuseToggle.compareDocumentPosition(chatIdInput) & Node.DOCUMENT_POSITION_FOLLOWING,
      ),
    ).toBe(true);

    await rerender({
      draft,
      idPrefix: 'new-notify',
      fieldErrors: { name: '渠道名称不能为空' },
      isCreate: true,
      sourceTelegramBotConfigured: true,
    });

    expect(
      screen.getByText(/填 0 将默认发送给消息源中的操作者 User ID/),
    ).toBeTruthy();
    expect(container.querySelector('#new-notify-bot-token')).toBeNull();

    await rerender({
      draft: { ...draft, use_source_bot: false },
      idPrefix: 'new-notify',
      fieldErrors: { name: '渠道名称不能为空' },
      isCreate: true,
      sourceTelegramBotConfigured: true,
    });

    expect(
      screen.getByText('填写接收通知的用户 ID，或群组、频道的负数 ID。'),
    ).toBeTruthy();
    expect(container.querySelector('#new-notify-bot-token')).not.toBeNull();
    expect(container.querySelector('#new-notify-api-url')).not.toBeNull();
  });

  test('edit mode places name and chat ID together before reuse switch and updates dynamic hints', async () => {
    const draft = makeTelegramDraft({ exists: true, use_source_bot: true });
    const { container, rerender } = render(NotificationProviderFields, {
      props: {
        draft,
        idPrefix: 'notify-tg-main',
        fieldErrors: {},
        isCreate: false,
        sourceTelegramBotConfigured: false,
      },
    });

    const nameInput = screen.getByLabelText('渠道名称');
    const chatIdInput = screen.getByLabelText('目标 Chat ID');
    const reuseToggle = screen.getByRole('checkbox', { name: '复用消息源机器人凭据' });

    const row = nameInput.closest('.s-row-2');
    expect(row).not.toBeNull();
    expect(row?.contains(chatIdInput)).toBe(true);
    expect(
      Boolean(row!.compareDocumentPosition(reuseToggle) & Node.DOCUMENT_POSITION_FOLLOWING),
    ).toBe(true);

    expect(
      screen.getByText(/填 0 将默认发送给消息源中的操作者 User ID/),
    ).toBeTruthy();
    expect(container.querySelector('#notify-tg-main-bot-token')).toBeNull();

    await rerender({
      draft: { ...draft, use_source_bot: false },
      idPrefix: 'notify-tg-main',
      fieldErrors: {},
      isCreate: false,
      sourceTelegramBotConfigured: false,
    });

    expect(
      screen.getByText('填写接收通知的用户 ID，或群组、频道的负数 ID。'),
    ).toBeTruthy();
    expect(container.querySelector('#notify-tg-main-bot-token')).not.toBeNull();
  });
});
