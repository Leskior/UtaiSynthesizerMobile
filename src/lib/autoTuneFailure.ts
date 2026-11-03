/** Shape/type errors cannot heal by running the same graph every minute. */
export function isAutoTuneModelError(error: unknown): boolean {
  return /AUTOTUNE_(?:SHAPE|NO_OUTPUT)|(?:Reshape|node_view_).*?(?:shape|reshape)|INVALID_GRAPH|INVALID_ARGUMENT.*?(?:dimension|type)/is.test(String(error));
}
export const AUTOTUNE_RETRY_EVENT = "utai-autotune-retry";
