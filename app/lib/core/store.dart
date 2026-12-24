// W2a param store: confirmed values and optimistic pending
// edits. Pure Dart: no Flutter, no transport.
//
// Keep every confirmed position. Tolerances apply only when matching a
// submitted edit to a reply, never when storing what the desk reported.
library;

/// Wire param value: string | bool | finite number (mirrors TS ParamValue).
typedef ParamValue = Object;

const int confirmTimeoutMs = 2000;

/// How long after a drag its last position may still go out, because an
/// earlier step was slow or got lost.
const int lateMoveMs = 10000;

/// How often a step of a drag that did not get through is sent, and the pause
/// before the next time.
const int moveTries = 3, moveRetryMs = 300;

/// Confirmed per-channel values (channel -> id -> engineering value).
typedef ChannelValues = Map<int, Map<String, ParamValue>>;

class PendingEdit {
  final ParamValue value;
  final double atMs;
  bool _held;
  bool get held => _held;
  final double? expectedPosition;

  PendingEdit({
    required this.value,
    required this.atMs,
    this._held = false,
    this.expectedPosition,
  });

  void markDispatched() => _held = false;

  bool matches(ParamValue observed) {
    final expected = expectedPosition;
    if (expected == null) return valuesEqual(value, observed);
    // Allow f32 serialization noise. A neighboring position is a different edit.
    return observed is num && (observed - expected).abs() <= 2e-7;
  }
}

/// Optimistic edits awaiting confirmation, keyed `${ch}:${id}`.
typedef PendingMap = Map<String, PendingEdit>;

class StoreMaps {
  final ChannelValues confirmed = {};
  final PendingMap pending = {};
}

String pendingKey(int ch, String id) => '$ch:$id';

/// True for relay-usable values (non-finite numbers are never confirmed).
bool validValue(Object? v) =>
    v is String || v is bool || (v is num && v.isFinite);

/// Merge a `params` diff/snapshot into the confirmed map. Skips invalid
/// entries; returns true when anything changed.
bool applyParams(StoreMaps maps, int ch, Map<String, ParamValue> values) {
  if (ch < 0) return false;
  var changed = false;
  for (final e in values.entries) {
    if (e.key.isEmpty || !validValue(e.value)) continue;
    final slot = maps.confirmed.putIfAbsent(ch, () => {});
    if (slot[e.key] != e.value) {
      slot[e.key] = e.value;
      changed = true;
    }
    confirmInto(maps.pending, pendingKey(ch, e.key), e.value);
  }
  return changed;
}

/// Numbers compare within the desk quantization step; other types compare
/// by identity.
bool valuesEqual(ParamValue? a, ParamValue b) {
  if (a is num && b is num) return (a - b).abs() < 2e-3;
  return a == b;
}

bool confirmInto(PendingMap pending, String key, ParamValue value) {
  final edit = pending[key];
  if (edit == null) return false;
  if (!edit.held && edit.matches(value)) {
    pending.remove(key);
    return true;
  }
  return false;
}

/// The display shows the pending value at once, before confirmation.
String noteOptimistic(
    StoreMaps maps, int ch, String id, ParamValue value, double nowMs,
    {bool held = false, double? expectedPosition}) {
  final key = pendingKey(ch, id);
  maps.pending[key] = PendingEdit(value: value, atMs: nowMs,
      held: held, expectedPosition: expectedPosition);
  return key;
}

/// Whether a control visibly jumps back from [wanted] to [actual]. Mixers
/// round numbers to their own steps, which is not a refusal.
bool jumpsBack(ParamValue wanted, ParamValue? actual) {
  if (wanted is num && actual is num) {
    final off = (wanted - actual).abs();
    return off > .02 && off > wanted.abs() * .05;
  }
  return wanted is bool && actual is bool && wanted != actual ||
      wanted is String && actual is String && wanted != actual;
}

Map<String, PendingEdit> sweepPending(
    PendingMap pending, double nowMs, int timeoutMs) {
  final expired = <String, PendingEdit>{};
  for (final e in pending.entries.toList()) {
    if (nowMs - e.value.atMs >= timeoutMs) {
      pending.remove(e.key);
      expired[e.key] = e.value;
    }
  }
  return expired;
}

({int ch, String id})? splitKey(String key) {
  final i = key.indexOf(':');
  if (i <= 0) return null;
  final ch = int.tryParse(key.substring(0, i));
  final id = key.substring(i + 1);
  if (ch == null || ch < 0 || id.isEmpty) return null;
  return (ch: ch, id: id);
}

/// Pending optimistic edits win over confirmed values in the display.
ParamValue? optimisticValue(StoreMaps maps, int ch, String id) =>
    maps.pending[pendingKey(ch, id)]?.value ?? maps.confirmed[ch]?[id];

bool isPending(StoreMaps maps, int ch, String id) =>
    maps.pending.containsKey(pendingKey(ch, id));

bool confirmedKnown(StoreMaps maps, int ch, String id) =>
    maps.confirmed[ch]?.containsKey(id) ?? false;

