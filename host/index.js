// Node entry: the shell facade.
import { lazyAdapter, nodeLoader } from "./node/load.js";
import { createFacade, defineCommand, getCommandNames, getJavaScriptCommandNames, getNetworkCommandNames, getPythonCommandNames } from "./core/facade.js";
import { AsyncCapabilityError, ExecutionAbortedError, KernelPoisonedError, NotSupportedError } from "./core/errors.js";
import * as bytes from "./core/bytes.js";

// B1 family dispatch (spike, internal): the node-private loader that binds a family to one shell instance.
// It reads a module from disk, so it ships beside the Node adapters and loads on the first call only.
const familyLoader = lazyAdapter("familyLoader");
const { Bash, InMemoryFs, MountableFs } = createFacade(nodeLoader, { browser: false, loadFamily: familyLoader });

export { Bash, InMemoryFs, MountableFs, defineCommand, getCommandNames, getNetworkCommandNames, getPythonCommandNames, getJavaScriptCommandNames };
export { AsyncCapabilityError, ExecutionAbortedError, KernelPoisonedError, NotSupportedError };
export { OverlayFs } from "./node/overlay-fs.js";
export { ReadWriteFs } from "./node/read-write-fs.js";
export const { EMPTY_BYTES, bytesOutput, decodeBytesToUtf8, encodeUtf8ToBytes, latin1FromBytes, stdoutAsBytes, stdoutKind, textOutput, unsafeBytesFromLatin1 } = bytes;
