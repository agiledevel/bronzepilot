import { isRecord } from "../validation.ts";

/** JSON-like fields in a synthetic trace, before validation of their values. */
export type Fields = Record<string, unknown>;

/** Require precisely the fields a synthetic transition can consume. */
export function exactFields(value: unknown, fields: readonly string[]): value is Fields {
  return (
    isRecord(value) &&
    Object.keys(value).length === fields.length &&
    fields.every((field) => Object.hasOwn(value, field))
  );
}

/** Require a bounded dense array before inspecting its items. */
export function boundedList(value: unknown, limit: number): value is unknown[] {
  if (!Array.isArray(value) || value.length > limit) return false;
  for (let index = 0; index < value.length; index += 1)
    if (!Object.hasOwn(value, index)) return false;
  return true;
}

/** Synthetic timestamps and lengths are nonnegative safe integers. */
export function natural(value: unknown): value is number {
  return typeof value === "number" && Number.isSafeInteger(value) && value >= 0;
}

/** Keep fabricated identities bounded and free of control characters. */
export function identityLabel(value: unknown): value is string {
  return typeof value === "string" && /^[a-zA-Z0-9._:-]{1,128}$/u.test(value);
}
