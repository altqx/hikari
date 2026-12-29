import type { RelayTarget } from "./protocol";
import { ProviderError } from "./providers/errors";
import { sendChecked, type Relay, type RelayRequest } from "./providers/relay";

export interface RelayedHttpResult {
    status: number;
    headers: Headers;
    text: string;
}

export async function sendRelayRequest(
    relay: Relay,
    request: RelayRequest,
    signal: AbortSignal,
): Promise<RelayedHttpResult> {
    const response = await sendChecked(relay, request, signal);
    return { status: response.status, headers: response.headers, text: await response.text() };
}

export interface MultipartFileUpload {
    target: RelayTarget;
    url: string;
    headers: [string, string][];
    fields: Record<string, string>;
    fileFieldName: string;
    fileName: string;
    mimeType: string;
    fileHandle: string;
    offset?: number;
    length?: number;
}

const kControlChars = /[\x00-\x1f\x7f]/;
const kQuotedParamForbidden = /[\x00-\x1f\x7f"\\]/;

function assertValidHeaderToken(value: string, label: string): void {
    if (!value || kControlChars.test(value))
        throw new ProviderError("rejected", `Invalid ${label} in multipart upload`);
}

function assertValidQuotedParam(value: string, label: string): void {
    if (!value || kQuotedParamForbidden.test(value))
        throw new ProviderError("rejected", `Invalid ${label} in multipart upload`);
}

/** Streams a multipart/form-data file upload via Rust's `bodyFileHandle` without base64-encoding the file over IPC. */
export async function uploadMultipartFileHandle(
    relay: Relay,
    upload: MultipartFileUpload,
    signal: AbortSignal,
): Promise<RelayedHttpResult> {
    assertValidQuotedParam(upload.fileFieldName, "fileFieldName");
    assertValidQuotedParam(upload.fileName, "fileName");
    assertValidHeaderToken(upload.mimeType, "mimeType");
    for (const [key, value] of Object.entries(upload.fields)) {
        assertValidQuotedParam(key, "field name");
        if (value.includes("\0"))
            throw new ProviderError("rejected", "Invalid NUL byte in multipart field value");
    }
    const boundary = `hikari-upload-${crypto.randomUUID()}`;
    const preambleParts: string[] = [];
    for (const [key, value] of Object.entries(upload.fields)) {
        preambleParts.push(
            `--${boundary}\r\n`,
            `Content-Disposition: form-data; name="${key}"\r\n\r\n`,
            `${value}\r\n`,
        );
    }
    preambleParts.push(
        `--${boundary}\r\n`,
        `Content-Disposition: form-data; name="${upload.fileFieldName}"; filename="${upload.fileName}"\r\n`,
        `Content-Type: ${upload.mimeType}\r\n\r\n`,
    );
    const bodyPrefix = new TextEncoder().encode(preambleParts.join(""));
    const bodySuffix = new TextEncoder().encode(`\r\n--${boundary}--\r\n`);
    const headers: [string, string][] = [
        ...upload.headers.filter(([name]) => name.toLowerCase() !== "content-type"),
        ["content-type", `multipart/form-data; boundary=${boundary}`],
    ];
    return sendRelayRequest(relay, {
        target: upload.target,
        method: "POST",
        url: upload.url,
        headers,
        bodyFileHandle: upload.fileHandle,
        bodyFileOffset: upload.offset,
        bodyFileLength: upload.length,
        bodyPrefix,
        bodySuffix,
    }, signal);
}

export interface RawFileUpload {
    target: RelayTarget;
    method?: string;
    url: string;
    headers: [string, string][];
    fileHandle: string;
    offset?: number;
    length?: number;
}

/** Streams raw file bytes from a confined `ClipStore` handle via Rust's HTTP relay. */
export function uploadRawFileHandle(
    relay: Relay,
    upload: RawFileUpload,
    signal: AbortSignal,
): Promise<RelayedHttpResult> {
    return sendRelayRequest(relay, {
        target: upload.target,
        method: upload.method ?? "POST",
        url: upload.url,
        headers: upload.headers,
        bodyFileHandle: upload.fileHandle,
        bodyFileOffset: upload.offset,
        bodyFileLength: upload.length,
    }, signal);
}
