import type { RelayTarget } from "./protocol";
import { errorDetail, kindOfStatus, ProviderError } from "./providers/errors";
import type { Relay, RelayRequest, RelayResponse } from "./providers/relay";

const kNoBody = new Set([101, 103, 204, 205, 304]);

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
    let response: RelayResponse;
    try {
        response = await relay.send(request, signal);
    } catch (error) {
        if (signal.aborted)
            throw signal.reason ?? error;
        throw error;
    }
    const headers = new Headers(response.headers);
    const body = kNoBody.has(response.status) || request.method === "HEAD" ? null : response.body;
    const text = body ? await new Response(body).text() : "";
    if (response.status >= 300)
        throw new ProviderError(kindOfStatus(response.status), errorDetail(text), response.status);
    return { status: response.status, headers, text };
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
