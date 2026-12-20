import {
  Address,
  BASE_FEE,
  nativeToScVal,
  Operation,
  scValToNative,
  SorobanRpc,
  TransactionBuilder,
  xdr,
} from "@stellar/stellar-sdk";
import { config } from "./config";
import { signWithFreighter } from "./freighter";
import { mapSorobanErrorMessage } from "./errors";
import { invokeContract, submitTransaction } from "./contract";
import {
  e2eMockDeployRoyaltySplitter,
  isE2eMockChain,
} from "./e2e-chain-mock";
import { getTokenConfigByAddress } from "@/config/tokens";
import { assertValidSplit, type SplitterRecipient } from "./splitter-shares";

export type { SplitterRecipient } from "./splitter-shares";

/** The token a splitter pays out in, with what is needed to display amounts. */
export interface SplitterToken {
  address: string;
  symbol: string;
  decimals: number;
}

/** The splitter's undistributed balance, in the token's base units. */
export interface PendingBalance {
  amount: bigint;
  token: SplitterToken;
}

/** Stellar asset contracts use 7 decimals; SEP-41 tokens report their own. */
const DEFAULT_TOKEN_DECIMALS = 7;

function getRpc(): SorobanRpc.Server {
  return new SorobanRpc.Server(config.rpcUrl, { allowHttp: false });
}

function getNetworkPassphrase(): string {
  return config.networkPassphrase;
}

function randomSalt(): Buffer {
  const salt = Buffer.alloc(32);
  if (typeof window !== "undefined" && window.crypto) {
    window.crypto.getRandomValues(salt);
  } else {
    for (let i = 0; i < 32; i++) salt[i] = Math.floor(Math.random() * 256);
  }
  return salt;
}

function extractContractAddress(
  result: SorobanRpc.Api.GetSuccessfulTransactionResponse,
): string {
  const returnVal = result.returnValue;
  if (!returnVal) {
    throw new Error("No contract address returned from deployment.");
  }

  const native = scValToNative(returnVal);

  if (native instanceof Address) {
    return native.toString();
  }

  if (typeof native === "string") {
    return native;
  }

  throw new Error("Could not determine deployed contract address.");
}

export async function deployRoyaltySplitter(
  deployerPublicKey: string,
  recipients: SplitterRecipient[],
): Promise<string> {
  try {
    // Check before deploying: if `initialize` reverted after the deploy, the
    // new contract would be left on-chain uninitialised.
    assertValidSplit(recipients);

    if (isE2eMockChain()) {
      return e2eMockDeployRoyaltySplitter(deployerPublicKey, recipients);
    }

    const wasmHashHex = config.splitterWasmHash;
    if (!wasmHashHex) {
      throw new Error(
        "Royalty Splitter WASM hash not configured. Set NEXT_PUBLIC_SPLITTER_WASM_HASH.",
      );
    }

    const wasmHash = Buffer.from(wasmHashHex, "hex");
    if (wasmHash.length !== 32) {
      throw new Error("Invalid WASM hash length — expected 32 bytes.");
    }

    const salt = randomSalt();
    const rpc = getRpc();
    const deployerAddress = new Address(deployerPublicKey);

    const account = await rpc.getAccount(deployerPublicKey);

    const createContractArgs = new xdr.CreateContractArgs({
      contractIdPreimage: xdr.ContractIdPreimage.contractIdPreimageFromAddress(
        new xdr.ContractIdPreimageFromAddress({
          address: deployerAddress.toScAddress(),
          salt,
        }),
      ),
      executable: xdr.ContractExecutable.contractExecutableWasm(wasmHash),
    });

    const deployFunc = xdr.HostFunction.hostFunctionTypeCreateContract(createContractArgs);

    // Deploying is a create-contract host function, not a contract call, so
    // it cannot go through invokeContract; submitTransaction covers the rest.
    const deployTx = new TransactionBuilder(account, {
      fee: BASE_FEE,
      networkPassphrase: getNetworkPassphrase(),
    })
      .addOperation(
        Operation.invokeHostFunction({
          func: deployFunc,
          auth: [],
        }),
      )
      .setTimeout(30)
      .build();

    const deployResult = await submitTransaction(deployTx);
    const contractAddress = extractContractAddress(deployResult);

    await initializeSplitter(deployerPublicKey, contractAddress, recipients);

    return contractAddress;
  } catch (error) {
    console.error("Failed to deploy royalty splitter:", error);
    throw error instanceof Error ? error : new Error(String(error));
  }
}

/**
 * Arguments for the splitter's `initialize(token, beneficiaries, shares)`:
 * `shares` is a `Vec<u32>` of basis points, in beneficiary order.
 */
export function buildInitializeArgs(
  tokenAddress: string,
  recipients: SplitterRecipient[],
): xdr.ScVal[] {
  return [
    new Address(tokenAddress).toScVal(),
    nativeToScVal(
      recipients.map((r) => new Address(r.address)),
      { type: "vec" },
    ),
    xdr.ScVal.scvVec(
      recipients.map((r) => nativeToScVal(r.shareBps, { type: "u32" })),
    ),
  ];
}

async function initializeSplitter(
  callerPublicKey: string,
  contractId: string,
  recipients: SplitterRecipient[],
): Promise<void> {
  await invokeContract(
    callerPublicKey,
    "initialize",
    buildInitializeArgs(config.usdcContractAddress || callerPublicKey, recipients),
    false,
    contractId,
  );
}

export async function getSplitterRecipients(
  contractId: string,
  publicKey?: string,
): Promise<SplitterRecipient[]> {
  try {
    if (!publicKey) {
      throw new Error("Public key is required to fetch splitter recipients. Please connect your wallet.");
    }

    const [beneficiariesVal, sharesVal] = await Promise.all([
      invokeContract(publicKey, "get_beneficiaries", [], true, contractId),
      invokeContract(publicKey, "get_shares", [], true, contractId),
    ]);

    const beneficiaries = scValToNative(beneficiariesVal) as Address[];
    const shares = scValToNative(sharesVal) as number[];

    return beneficiaries.map((addr, i) => ({
      address: addr instanceof Address ? addr.toString() : String(addr),
      shareBps: Number(shares[i] || 0),
    }));
  } catch (error) {
    console.error("Failed to fetch splitter recipients:", error);
    throw error instanceof Error ? error : new Error(String(error));
  }
}

function addressToString(value: unknown): string {
  return value instanceof Address ? value.toString() : String(value);
}

/**
 * Reads the token a splitter pays out in (`get_token`) and resolves its symbol
 * and decimals: from the app's token config when it is a known token,
 * otherwise from the token contract itself (SEP-41 `symbol` / `decimals`).
 */
export async function getSplitterToken(
  contractId: string,
  publicKey: string,
): Promise<SplitterToken> {
  const tokenVal = await invokeContract(publicKey, "get_token", [], true, contractId);
  const address = addressToString(scValToNative(tokenVal));

  const known = getTokenConfigByAddress(address);
  if (known) {
    return { address, symbol: known.symbol, decimals: known.decimals };
  }

  const [symbol, decimals] = await Promise.all([
    invokeContract(publicKey, "symbol", [], true, address)
      .then((val) => String(scValToNative(val)))
      .catch(() => null),
    invokeContract(publicKey, "decimals", [], true, address)
      .then((val) => Number(scValToNative(val)))
      .catch(() => null),
  ]);

  return {
    address,
    // The native asset's contract reports its symbol as "native".
    symbol:
      symbol === "native"
        ? "XLM"
        : symbol || `${address.slice(0, 4)}…${address.slice(-4)}`,
    decimals:
      decimals !== null && Number.isInteger(decimals) && decimals >= 0
        ? decimals
        : DEFAULT_TOKEN_DECIMALS,
  };
}

/**
 * The splitter's undistributed balance of its payout token. Token balances
 * are `i128`, so the amount is a `bigint` in the token's base units.
 */
export async function getPendingBalance(
  contractId: string,
  publicKey?: string,
): Promise<PendingBalance> {
  if (!publicKey) {
    throw new Error("Public key is required to fetch pending balance. Please connect your wallet.");
  }

  const token = await getSplitterToken(contractId, publicKey);

  const balanceVal = await invokeContract(
    publicKey,
    "balance",
    [new Address(contractId).toScVal()],
    true,
    token.address,
  );

  return { amount: BigInt(scValToNative(balanceVal) as bigint | number | string), token };
}

/**
 * Pays the splitter's balance out to its beneficiaries. `distribute` reverts
 * with `InvalidToken` unless it is given the splitter's own payout token, so
 * that token is used — passed in when already known, otherwise read from the
 * splitter.
 */
export async function distributeRoyalties(
  userPublicKey: string,
  contractId: string,
  tokenAddress?: string,
): Promise<void> {
  const token = new Address(
    tokenAddress ?? (await getSplitterToken(contractId, userPublicKey)).address,
  );
  const callerAddress = new Address(userPublicKey);

  await invokeContract(
    userPublicKey,
    "distribute",
    [token.toScVal(), callerAddress.toScVal()],
    false,
    contractId,
  );
}
