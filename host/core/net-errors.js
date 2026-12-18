// WIT net-error-code and curl diagnostics. Never attach the host policy or headers.
export class NetworkAccessDeniedError extends Error {
  constructor(url, reason = "URL not in allow-list") {
    super(`Network access denied: ${reason}: ${url}`);
    this.name = "NetworkAccessDeniedError";
    this.code = "access-denied";
  }
}

export class MethodNotAllowedError extends Error {
  constructor(method, allowed) {
    super(`HTTP method '${method}' not allowed. Allowed methods: ${allowed.join(", ")}`);
    this.name = "MethodNotAllowedError";
    this.code = "method-not-allowed";
  }
}

export class RedirectNotAllowedError extends Error {
  constructor(url) {
    super(`Redirect target not in allow-list: ${url}`);
    this.name = "RedirectNotAllowedError";
    this.code = "redirect-denied";
  }
}

export class TooManyRedirectsError extends Error {
  constructor(max) {
    super(`Too many redirects (max: ${max})`);
    this.name = "TooManyRedirectsError";
    this.code = "too-many-redirects";
  }
}

export class ResponseTooLargeError extends Error {
  constructor(max) {
    super(`Response body too large (max: ${max} bytes)`);
    this.name = "ResponseTooLargeError";
    this.code = "response-too-large";
  }
}
