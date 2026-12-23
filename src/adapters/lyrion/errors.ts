import type { AdapterErrorShape } from "./types";

export type AdapterErrorCode =
  | "ADAPTER_NOT_CONNECTED"
  | "ADAPTER_UNSUPPORTED"
  | "ADAPTER_UNKNOWN_CAPABILITY"
  | "ADAPTER_INVALID_ARGUMENT";

/**
 * Error type for the adapter boundary. Errors are never converted into
 * successful empty results; callers must surface or handle them explicitly.
 */
export class AdapterError extends Error implements AdapterErrorShape {
  readonly code: AdapterErrorCode;
  readonly retryable: boolean;
  readonly details?: Record<string, unknown>;

  constructor(
    code: AdapterErrorCode,
    message: string,
    options: { retryable?: boolean; details?: Record<string, unknown> } = {},
  ) {
    super(message);
    this.name = "AdapterError";
    this.code = code;
    this.retryable = options.retryable ?? false;
    if (options.details) this.details = options.details;
  }

  toShape(): AdapterErrorShape {
    return {
      code: this.code,
      message: this.message,
      retryable: this.retryable,
      ...(this.details ? { details: this.details } : {}),
    };
  }
}

export function isAdapterError(value: unknown): value is AdapterError {
  return value instanceof AdapterError;
}

/** Normalize an unknown rejection into AdapterError without hiding it. */
export function toAdapterError(value: unknown): AdapterError {
  if (value instanceof AdapterError) return value;
  if (typeof value === "object" && value !== null) {
    const candidate = value as {
      code?: unknown;
      message?: unknown;
      retryable?: unknown;
      details?: unknown;
    };
    if (typeof candidate.code === "string" && typeof candidate.message === "string") {
      return new AdapterError(
        candidate.code === "ADAPTER_UNSUPPORTED"
          ? "ADAPTER_UNSUPPORTED"
          : candidate.code === "ADAPTER_UNKNOWN_CAPABILITY"
            ? "ADAPTER_UNKNOWN_CAPABILITY"
            : "ADAPTER_NOT_CONNECTED",
        candidate.message,
        {
          retryable: Boolean(candidate.retryable),
          ...(typeof candidate.details === "object" && candidate.details !== null
            ? { details: candidate.details as Record<string, unknown> }
            : {}),
        },
      );
    }
  }
  if (typeof value === "string") {
    return new AdapterError("ADAPTER_NOT_CONNECTED", value);
  }
  return new AdapterError("ADAPTER_NOT_CONNECTED", "Lyrion adapter is not connected");
}
