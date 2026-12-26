export function parseIntegerValue(
  raw: string | number,
  label: string,
): { value: number } | { error: string } {
  const trimmed = String(raw).trim();
  if (!/^-?\d+$/.test(trimmed)) {
    return { error: `${label}必须是整数` };
  }
  const parsed = Number(trimmed);
  if (!Number.isSafeInteger(parsed)) {
    return { error: `${label}数值超出安全整数范围` };
  }
  return { value: parsed };
}
