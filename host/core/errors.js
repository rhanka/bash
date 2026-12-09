// Error classes of the facade (spec 7.1, 7.4, 7.6).

/** Thrown or rejected by every call on an instance after a kernel trap (EVOL D8). */
export class KernelPoisonedError extends Error {
  constructor(message = "sandbox instance failed") {
    super(message);
    this.name = "KernelPoisonedError";
  }
}

/** `execSync` was asked to run with an asynchronous capability configured. */
export class AsyncCapabilityError extends Error {
  constructor(message = "execSync cannot be used with an asynchronous capability") {
    super(message);
    this.name = "AsyncCapabilityError";
  }
}

/** The feature is not part of this package: only `transform()` and `registerTransformPlugin()`. */
export class NotSupportedError extends Error {
  constructor(message = "not supported") {
    super(message);
    this.name = "NotSupportedError";
  }
}

/** Raised by the wrappers of a revoked scope (EVOL D9). */
export class ExecutionAbortedError extends Error {
  constructor(message = "execution aborted") {
    super(message);
    this.name = "ExecutionAbortedError";
  }
}
