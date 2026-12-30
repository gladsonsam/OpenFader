// Cmd builders (client -> engine) and Event parsers (engine -> client).
// Same wire protocol as the WS relay (`openfader_engine::protocol`);
// unknown event types are ignored for interop.
export 'engine_protocol.dart';

import 'dart:typed_data';

import 'core/client_policy.dart';
import 'core/master_updates.dart';
import 'core/mixer_check.dart';
import 'core/model_names.dart';
import 'core/monitor_page.dart';
import 'core/plain_error.dart';
import 'core/plain_key.dart';
import 'core/provider_diagnostics.dart';
import 'core/steady_clock.dart';
import 'core/strip_name.dart';

import 'core/output_meters.dart';
import 'core/local_library.dart';
import 'core/destination_controls.dart';
import 'core/setup_action.dart';
import 'core/output_relationships.dart';
import 'core/fx_presets.dart';
import 'core/fx_edit.dart';
export 'core/fx_edit.dart';
export 'core/local_library.dart';
export 'core/destination_controls.dart';
export 'core/output_relationships.dart';
export 'core/plain_key.dart';
export 'core/strip_name.dart';

/// Passive native desk reports, separate from OpenFader's local scene library.
/// `complete` distinguishes a validated stored-show catalogue from partial pushes.
enum NativeSnapshotsStatus { unknown, unsupported, unavailable, loading, ready }

class NativeSnapshotSlotVm {
  final int slot;
  final String name;

  const NativeSnapshotSlotVm._(this.slot, this.name);

  @override
  bool operator ==(Object other) =>
      other is NativeSnapshotSlotVm && slot == other.slot && name == other.name;

  @override
  int get hashCode => Object.hash(slot, name);
}

class NativeSnapshotsVm {
  final String driver;

  /// Engine connection epoch, matching `sync_epoch`, not the RTA source epoch.
  final int? epoch;
  final bool supported;
  final bool readOnly;
  final NativeSnapshotsStatus status;
  final bool complete;
  final String? error;
  final List<NativeSnapshotSlotVm> slots;

  /// Last reported native recall id, not confirmation of mixer audio state.
  final int? current;

  const NativeSnapshotsVm.unknown({String driver = ''})
    : this._empty(driver, NativeSnapshotsStatus.unknown);

  const NativeSnapshotsVm.unsupported({String driver = ''})
    : this._empty(driver, NativeSnapshotsStatus.unsupported);

  const NativeSnapshotsVm._empty(this.driver, this.status)
    : complete = false,
      error = null,
      epoch = null,
      supported = false,
      readOnly = false,
      slots = const [],
      current = null;

  NativeSnapshotsVm._({
    required this.driver,
    this.epoch,
    required this.supported,
    required this.readOnly,
    required this.status,
    this.complete = false,
    this.error,
    List<NativeSnapshotSlotVm> slots = const [],
    this.current,
  }) : slots = List.unmodifiable(slots);

  static NativeSnapshotsVm fromCaps(String driver, Object? raw) {
    if (raw is! Map || raw['supported'] is! bool || raw['read_only'] is! bool) {
      return NativeSnapshotsVm.unknown(driver: driver);
    }
    if (raw['supported'] == false) {
      return NativeSnapshotsVm.unsupported(driver: driver);
    }
    if (raw['read_only'] != true) {
      return NativeSnapshotsVm.unknown(driver: driver);
    }
    return NativeSnapshotsVm._(
      driver: driver,
      supported: true,
      readOnly: true,
      status: NativeSnapshotsStatus.loading,
    );
  }

  NativeSnapshotsVm waiting({required bool connected}) => NativeSnapshotsVm._(
    driver: driver,
    supported: supported,
    readOnly: readOnly,
    status: connected
        ? NativeSnapshotsStatus.loading
        : NativeSnapshotsStatus.unavailable,
  );

  static bool _isSlot(Object? value) =>
      value is int && value >= 0 && value <= 0xffffffff;

  /// Reject malformed or contradictory frames atomically. Native u32 ids
  /// (including zero) stay intact; no local library numbering or labels apply.
  static NativeSnapshotsVm? fromJson(Map<String, dynamic> e) {
    final driver = e['driver'];
    final epoch = e['epoch'];
    final supported = e['supported'], readOnly = e['read_only'];
    final rawSlots = e['slots'], current = e['current'];
    final status = switch (e['status']) {
      'unsupported' => NativeSnapshotsStatus.unsupported,
      'unavailable' => NativeSnapshotsStatus.unavailable,
      'loading' => NativeSnapshotsStatus.loading,
      'ready' => NativeSnapshotsStatus.ready,
      _ => null,
    };
    if (driver is! String ||
        driver.trim().isEmpty ||
        epoch is! int ||
        epoch < 0 ||
        supported is! bool ||
        readOnly is! bool ||
        status == null ||
        rawSlots is! List ||
        (current != null && !_isSlot(current)) ||
        (supported &&
            (!readOnly || status == NativeSnapshotsStatus.unsupported)) ||
        (!supported && status != NativeSnapshotsStatus.unsupported)) {
      return null;
    }
    final slots = <NativeSnapshotSlotVm>[];
    final ids = <int>{};
    for (final row in rawSlots) {
      if (row is! Map || !_isSlot(row['slot']) || row['name'] is! String) {
        return null;
      }
      final slot = row['slot'] as int;
      if (!ids.add(slot)) return null;
      slots.add(NativeSnapshotSlotVm._(slot, row['name'] as String));
    }
    if (status != NativeSnapshotsStatus.ready &&
        (slots.isNotEmpty || current != null)) {
      return null;
    }
    slots.sort((a, b) => a.slot.compareTo(b.slot));
    return NativeSnapshotsVm._(
      driver: driver,
      epoch: epoch,
      supported: supported,
      readOnly: readOnly,
      status: status,
      slots: slots,
      current: current as int?,
      complete: e['complete'] == true,
      error: e['error'] is String ? e['error'] as String : null,
    );
  }

  @override
  bool operator ==(Object other) =>
      other is NativeSnapshotsVm &&
      driver == other.driver &&
      epoch == other.epoch &&
      supported == other.supported &&
      readOnly == other.readOnly &&
      status == other.status &&
      current == other.current &&
      complete == other.complete &&
      error == other.error &&
      slots.length == other.slots.length &&
      Iterable<int>.generate(slots.length)
          .every((i) => slots[i] == other.slots[i]);

  @override
  int get hashCode => Object.hash(
    driver,
    epoch,
    supported,
    readOnly,
    status,
    current,
    complete,
    error,
    Object.hashAll(slots),
  );
}

/// Measured audio bands with explicit provenance. Never infer a channel from
/// the current selection: a null [ch] is a shared/global analyser feed.
class AudioSpectrumFrame {
  final int? ch;
  final int? priorityBase;
  final int? selectorEpoch;
  final List<double> binsDb;
  final List<double> bandEdgesHz;
  /// Optional sustained tone in this exact frame, never a demo or shared feed.
  final int? feedbackCandidateBin;
  final String? feedbackCandidateId;
  final String source;
  final String position;
  final int epoch;
  final DateTime receivedAt;

  AudioSpectrumFrame._(
      {required this.ch,
      required this.priorityBase,
      required this.selectorEpoch,
      required List<double> binsDb,
      required List<double> bandEdgesHz,
      required this.feedbackCandidateBin,
      required this.feedbackCandidateId,
      required this.source,
      required this.position,
      required this.epoch,
      required this.receivedAt})
      : binsDb = List.unmodifiable(binsDb),
        bandEdgesHz = List.unmodifiable(bandEdgesHz);

  static const maxBins = 1024;
  static const expiry = Duration(milliseconds: 1500);
  bool get isShared => ch == null || position == 'shared';
  bool get isFresh => steadyNow().difference(receivedAt) < expiry;

  /// Provider human text supplies the source name; no selector mapping here.
  String get label {
    final name = source.replaceFirst(RegExp(r'\s*\(shared\)$'), '');
    return 'Analyzer, $name${isShared ? ', shared' : ''}';
  }

  static AudioSpectrumFrame? fromJson(Map<String, dynamic> e) {
    final bins = e['bins_db'], edges = e['band_edges_hz'];
    final channel = e['ch'], epoch = e['epoch'];
    final base = e['priority_base'], selector = e['selector_epoch'];
    final source = e['source'], position = e['position'];
    if (bins is! List ||
        bins.isEmpty ||
        bins.length > maxBins ||
        edges is! List ||
        edges.length != bins.length + 1 ||
        epoch is! int ||
        epoch < 0 ||
        (channel != null && (channel is! int || channel < 0)) ||
        (selector != null && (selector is! int || selector < 0 || selector > epoch)) ||
        (base != null && (base is! int || base < 0 || selector == null || channel == null)) ||
        source is! String ||
        source.trim().isEmpty ||
        source == 'unavailable' ||
        position is! String ||
        bins.any((v) => v is! num || !v.isFinite) ||
        edges.any((v) => v is! num || !v.isFinite || v <= 0)) {
      return null;
    }
    final frequencies = [for (final v in edges) (v as num).toDouble()];
    for (var i = 1; i < frequencies.length; i++) {
      if (frequencies[i] <= frequencies[i - 1]) return null;
    }
    final candidate = e['feedback_candidate_bin'];
    final observation = e['feedback_candidate_id'];
    final validCandidate = channel != null && base == null &&
        position.trim().isNotEmpty &&
        position.trim() != 'shared' &&
        candidate is int &&
        candidate >= 0 &&
        candidate < bins.length;
    return AudioSpectrumFrame._(
        ch: channel as int?,
        priorityBase: base as int?,
        selectorEpoch: selector as int?,
        binsDb: [for (final v in bins) (v as num).toDouble()],
        bandEdgesHz: frequencies,
        feedbackCandidateBin: validCandidate ? candidate : null,
        feedbackCandidateId: validCandidate &&
                observation is String &&
                observation.length == 24
            ? observation
            : null,
        source: source.trim(),
        position: position,
        epoch: epoch,
        receivedAt: steadyNow());
  }
}

/// Zero-based DCA strip indices and mute group indices holding a member.
typedef GroupMuteSources = ({List<int> dcas, List<int> groups});

/// One mixer strip as carried by the state event.
class Strip {
  final int ch;
  final String key;
  String name;
  double fader;
  bool muted;

  Strip({
    required this.ch,
    required this.key,
    required this.name,
    required this.fader,
    required this.muted,
  });

  factory Strip.fromJson(Map<String, dynamic> j) => Strip(
    ch: (j['ch'] as num).toInt(),
    key:
        (j['key'] as String?) ??
        'ch/${((j['ch'] as num).toInt() + 1).toString().padLeft(2, '0')}',
    name: (j['name'] as String?) ?? '',
    fader: ((j['fader'] as num?) ?? 0.0).toDouble(),
    muted: (j['muted'] as bool?) ?? false,
  );
}

// ---------------------------------------------------------------------------
// Binary frames (SPEC 2a header + protocol.rs constants).
// ---------------------------------------------------------------------------
const int binTypeMeters = 1;
const int binTypeGr = 2;
const int binTypeTaps = 3;
const int binTypeOutputs = 4;
const int binVersion = 1;
const int binHeaderLen = 12;

/// Decoded WS BINARY frame. `levels` for meters is linear 0..1; GR tap
/// levels are dB (24 dB full-scale); reduction rows are dB.
class BinaryFrame {
  final String kind; // 'meters' | 'gr' | 'taps' | 'outputs'
  final int seq;
  final int tMs;
  final String tap;
  final List<double> levels;
  final List<(int ch, double gate, double comp)> reductions;

  /// The same as an `output_levels` message without names.
  final Map<String, dynamic> outputs;

  const BinaryFrame._({
    required this.kind,
    required this.seq,
    required this.tMs,
    this.tap = '',
    this.levels = const [],
    this.reductions = const [],
    this.outputs = const {},
  });

  factory BinaryFrame.meters(int seq, int tMs, List<double> levels) =>
      BinaryFrame._(kind: 'meters', seq: seq, tMs: tMs, levels: levels);
  factory BinaryFrame.gr(
    int seq,
    int tMs,
    List<(int, double, double)> reductions,
  ) => BinaryFrame._(kind: 'gr', seq: seq, tMs: tMs, reductions: reductions);
  factory BinaryFrame.taps(int seq, int tMs, String tap, List<double> levels) =>
      BinaryFrame._(kind: 'taps', seq: seq, tMs: tMs, tap: tap, levels: levels);
  factory BinaryFrame.outputs(int seq, int tMs, Map<String, dynamic> outputs) =>
      BinaryFrame._(kind: 'outputs', seq: seq, tMs: tMs, outputs: outputs);
}

const List<String> _tapNames = ['in', 'post', 'gr_gate', 'gr_comp'];

/// Decode one WS BINARY frame. Returns null for short or unknown frames.
BinaryFrame? parseBinary(Uint8List bytes) {
  if (bytes.length < binHeaderLen) return null;
  if (bytes[1] != binVersion) return null;
  final view = ByteData.sublistView(bytes);
  final type = bytes[0];
  final n = view.getUint16(2, Endian.little);
  final seq = view.getUint32(4, Endian.little);
  final tMs = view.getUint32(8, Endian.little);
  if (type == binTypeMeters) {
    if (bytes.length < binHeaderLen + n * 2) return null;
    return BinaryFrame.meters(seq, tMs, [
      for (var i = 0; i < n; i++)
        view.getUint16(binHeaderLen + i * 2, Endian.little) / 65535,
    ]);
  }
  if (type == binTypeGr) {
    if (n < 1 || bytes.length < binHeaderLen + n * 3) return null;
    return BinaryFrame.gr(seq, tMs, [
      for (var at = binHeaderLen; at < binHeaderLen + n * 3; at += 3)
        (bytes[at], bytes[at + 1] / 4, bytes[at + 2] / 4),
    ]);
  }
  if (type == binTypeTaps) {
    if (bytes.length < binHeaderLen + 1 + n * 2) return null;
    final tapId = bytes[binHeaderLen];
    final tap = tapId < _tapNames.length ? _tapNames[tapId] : 'unknown-$tapId';
    final gr = tap == 'gr_gate' || tap == 'gr_comp';
    return BinaryFrame.taps(seq, tMs, tap, [
      for (var i = 0; i < n; i++)
        view.getUint16(binHeaderLen + 1 + i * 2, Endian.little) /
            65535 *
            (gr ? 24 : 1),
    ]);
  }
  if (type == binTypeOutputs) {
    var at = binHeaderLen + 24;
    if (bytes.length < at) return null;
    final levels = <List<double>>[];
    final reductions = <List<Object>>[];
    List<double> read(int count, double scale) => [
      for (var i = 0; i < count; i++, at += 2)
        view.getUint16(at, Endian.little) / scale,
    ];
    for (var row = 0; row < n; row++) {
      if (bytes.length <= at) return null;
      final counts = bytes[at++];
      final size = (counts & 15) + (counts >> 4);
      if (bytes.length < at + size * 2) return null;
      levels.add(read(counts & 15, 65535));
      if (counts >> 4 > 0) reductions.add([row, read(counts >> 4, 100)]);
    }
    int number(int offset) =>
        view.getUint32(binHeaderLen + offset, Endian.little);
    // Browsers have no getUint64. Every number fits in 53 bits.
    int wide(int offset) => number(offset) + number(offset + 4) * 0x100000000;
    return BinaryFrame.outputs(seq, tMs, {
      'type': 'output_levels',
      'epoch': wide(0),
      'source_generation': wide(8),
      'age_ms': number(16),
      'layout': number(20),
      'levels': levels,
      'reduction_db': reductions,
    });
  }
  return null;
}

/// Inverse of the Rust `encode_binary_batch`
/// (`crates/flutter_bridge/src/api.rs`): repeated `[u32 LE len][frame]`.
/// A short trailing tail is dropped, so a torn read degrades gracefully.
List<Uint8List> splitBinaryBatch(Uint8List blob) {
  final out = <Uint8List>[];
  if (blob.isEmpty) return out;
  final view = ByteData.sublistView(blob);
  var offset = 0;
  while (offset + 4 <= blob.length) {
    final len = view.getUint32(offset, Endian.little);
    offset += 4;
    if (offset + len > blob.length) break;
    out.add(Uint8List.sublistView(blob, offset, offset + len));
    offset += len;
  }
  return out;
}

// ---------------------------------------------------------------------------
// EngineState: parsed snapshot of the engine frames the app renders.
// Unknown event types are ignored for interop.
// ---------------------------------------------------------------------------

class SceneEntry {
  final int number;
  final String name;
  final bool current;
  const SceneEntry({
    required this.number,
    required this.name,
    this.current = false,
  });
}

class DeviceEntry {
  final String id;
  final String name;
  final String state;
  final String ip;
  final String model;
  final String firmware;
  const DeviceEntry({
    required this.id,
    required this.name,
    this.state = '',
    this.ip = '',
    this.model = '',
    this.firmware = '',
  });
}

/// A native HTTPS or browser HTTP endpoint hint, never a mixer capability.
class ServerEntry {
  final String id;
  final String name;
  final String url;
  final bool opensBrowser;
  const ServerEntry({
    required this.id,
    required this.name,
    required this.url,
    required this.opensBrowser,
  });

  static ServerEntry? fromMap(Map node) {
    final uri = Uri.tryParse(
      node['url'] is String ? node['url'] as String : '',
    );
    final port = node['port'];
    final browser = node['transport'] == 'browser';
    if (node['kind'] != 'server' ||
        node['id'] is! String ||
        uri == null ||
        uri.scheme != (browser ? 'http' : 'https') ||
        uri.host.isEmpty ||
        (node['transport'] != null &&
            node['transport'] != 'native' &&
            !browser) ||
        uri.userInfo.isNotEmpty ||
        uri.hasQuery ||
        uri.hasFragment ||
        (uri.path.isNotEmpty && uri.path != '/') ||
        port is! int ||
        port < 1 ||
        port > 65535 ||
        uri.port != port ||
        uri.host != node['ip']) {
      return null;
    }
    return ServerEntry(
      id: node['id'] as String,
      name: node['name'] is String
          ? node['name'] as String
          : 'OpenFader computer',
      url: uri.replace(path: '').toString(),
      opensBrowser: browser,
    );
  }
}

class FxSlot {
  final int slot;
  final String type;
  final bool on;
  final double level;
  final String? returnMeter;
  final String? controlTarget;
  final bool bypass;
  final String returnLabel;
  final Map<String, double> params;
  final Object? guard;
  bool get guarded => guard != null;

  /// Shown from before a console setting changed. Which effect the slot has now
  /// is still to be read, so nothing is sent to it.
  final bool kept;

  /// How access rules and presets name this slot.
  String get target =>
      controlTarget ?? 'fx/${slot.toString().padLeft(2, '0')}';

  FxAlgorithm? get algorithm {
    if (guard case {
      'driver': final String driver,
      'epoch': final int epoch,
      'generation': final int generation,
      'revision': final int revision,
    }) {
      if (driver.isEmpty ||
          type.isEmpty ||
          epoch < 0 ||
          generation < 0 ||
          revision < 0 ||
          slot <= 0) {
        return null;
      }
      return (
        driver: driver,
        epoch: epoch,
        generation: generation,
        slot: slot,
        name: type,
        revision: revision,
      );
    }
    return null;
  }

  FxParameter? parameter(String id) {
    final current = algorithm;
    final value = params[id];
    if (current == null ||
        value == null ||
        !value.isFinite ||
        value < 0 ||
        value > 1) {
      return null;
    }
    if (guard case {'params': final Map revisions}) {
      final revision = revisions[id];
      if (revision is int && revision > 0) {
        return (algorithm: current, id: id, revision: revision, value: value);
      }
    }
    return null;
  }

  // Accept only a complete, one-to-one mapping from the current slot. Bank
  // names, parameter order and similar labels cannot establish a pairing.
  late final Map<String, String> _pairs = _readPairs();

  Map<String, String> _readPairs() {
    if (guard case {'pairs': final List pairs, 'scope_revision': final int s}) {
      if (s < 0 || pairs.length * 2 != params.length) return const {};
      final result = <String, String>{};
      for (final pair in pairs) {
        if (pair case [final String a, final String b]) {
          if (a == b ||
              result.containsKey(a) ||
              result.containsKey(b) ||
              parameter(a) == null ||
              parameter(b) == null) {
            return const {};
          }
          result[a] = b;
          result[b] = a;
        } else {
          return const {};
        }
      }
      return result;
    }
    return const {};
  }

  int? get pairScope =>
      _pairs.isEmpty ? null : (guard as Map)['scope_revision'] as int;

  FxPair? pairFor(String id) {
    final peer = _pairs[id];
    final other = peer == null ? null : parameter(peer);
    return other == null ? null : (other: other, scopeRevision: pairScope!);
  }

  FxSlot(
      {required this.slot,
      required this.type,
      this.on = true,
      this.level = double.nan,
      this.returnMeter,
      this.controlTarget,
      this.guard,
      this.bypass = false,
      this.returnLabel = '',
      this.kept = false,
      Map<String, double>? params})
      : params = params ?? {};
}

/// Provider-advertised guarded processor applicability for exact strip keys.
class GuardedProcessorTargets {
  const GuardedProcessorTargets(this.processor, this.stripKeys);
  final String processor;
  final Set<String> stripKeys;

  Map<String, Object> toJson() => {
    'processor': processor,
    'strip_keys': stripKeys.toList()..sort(),
  };
}

/// What a connection attempt is doing, as the engine reports it. Counts are
/// real reads of this mixer, and 0 while its layout is not known yet.
class LoadProgress {
  const LoadProgress({
    required this.stage,
    this.stageDone = 0,
    this.stageTotal = 0,
    this.done = 0,
    this.total = 0,
    this.missing = 0,
  });

  factory LoadProgress.read(Map<String, dynamic> e) {
    int count(String key) => (e[key] as num?)?.toInt() ?? 0;
    return LoadProgress(
      stage: e['stage'] as String? ?? '',
      stageDone: count('stage_done'),
      stageTotal: count('stage_total'),
      done: count('done'),
      total: count('total'),
      missing: count('missing'),
    );
  }

  final String stage;
  final int stageDone;
  final int stageTotal;
  final int done;
  final int total;
  final int missing;

  bool get finished => stage == 'done';

  /// Faders and mutes of every strip are in.
  bool get levelsReady =>
      total > 0 && stage != 'levels' && stage != 'mutes' || finished;

  /// Names and colors too, but for what the mixer leaves unanswered.
  bool get namesReady => levelsReady && stage != 'names';

  /// Null while there is nothing to count yet.
  double? get fraction => finished
      ? 1
      : total == 0
      ? null
      : done / total;

  String get label => switch (stage) {
    'finding' => 'Finding the mixer',
    'opening' => 'Opening the connection',
    'levels' => 'Reading faders',
    'mutes' => 'Reading mutes and pan',
    'names' => 'Reading names',
    'inputs' => 'Reading inputs',
    'eq' => 'Reading EQ',
    'processing' => 'Reading dynamics and sends',
    'done' => 'Ready',
    _ => 'Connecting',
  };

  String get count => stageTotal == 0 ? '' : '$stageDone of $stageTotal';
}

class EngineState {
  /// Has its own listener: it changes many times a second.
  LoadProgress? _loadProgress;
  LoadProgress? get loadProgress => _loadProgress;
  void Function()? onLoadProgress;
  set loadProgress(LoadProgress? next) {
    if (identical(next, _loadProgress)) return;
    _loadProgress = next;
    onLoadProgress?.call();
  }

  String clientId = '';
  ClientPolicy? _clientPolicy;
  bool _policyAware = false;
  bool _waitingForHello = false;
  bool _hostStateSeen = false;
  ClientPolicy? get clientPolicy =>
      _waitingForHello ? ClientPolicy.pending : _clientPolicy;

  // A restarted host may reuse actor IDs and connection epochs. Its first
  // snapshot belongs to a fresh actor even if the driver and ID are equal.
  void beginHostSession({required bool replacement}) {
    _waitingForHello = true;
    _hostStateSeen = false;
    engineVersion = '';
    if (!replacement) return;
    clientId = '';
    _syncEpoch = null;
    awaitClientPolicy();
    _resetDesk();
    resetLocalLibraryStatus();
    scenes = [];
    shows = {};
    protectedStrips = {};
    devices = [];
    deviceOperationComplete = null;
  }

  bool get _allStripsAllowed {
    final policy = _clientPolicy;
    return policy == null || policy.allowedStrips == null ||
        strips.isNotEmpty && strips.every((s) => policy.allowsStrip(s.ch));
  }

  bool get serverSetupAllowed =>
      clientPolicy == null ||
      clientPolicy!.allowMain && clientPolicy!.allowRename &&
          clientPolicy!.maxFader == 1 && _allStripsAllowed;

  bool get serverNativeWriteAllowed =>
      clientPolicy == null ||
      clientPolicy!.allowMain && clientPolicy!.allowRecall &&
          clientPolicy!.maxFader == 1 && _allStripsAllowed;

  // The actor survives a desk switch. A new actor must supply its own
  // permissions once a policy-capable host has been observed.
  bool awaitClientPolicy() {
    if (!_policyAware || identical(_clientPolicy, ClientPolicy.pending)) {
      return false;
    }
    _clientPolicy = ClientPolicy.pending;
    return true;
  }

  String driver = 'sim';

  /// A model of [driver] is open to make a show for it, without a mixer.
  bool prepared = false;

  /// Nothing that is changed goes to a mixer.
  bool get noMixer => driver == 'sim' || prepared;

  /// [model] for a person. Working offline there is none.
  String get shownModel => driver == 'sim' ? 'Offline' : ModelNames.of(model);

  /// The name of the open mixer, or its model before that is read.
  String get shownLinkName => linkName.isEmpty || linkName == model
      ? ModelNames.of(model)
      : linkName;
  List<Strip> _strips = [];

  /// Without those the host does not show to this device.
  List<Strip> get strips => _strips;
  set strips(List<Strip> next) {
    _laidOut = next;
    _strips = _hidden.isEmpty
        ? next
        : [
            for (final strip in next)
              if (!_hidden.contains(strip.ch)) strip,
          ];
  }

  Set<int> _hidden = const {};

  /// Also the hidden ones, to check what the host says about all strips.
  List<Strip> _laidOut = [];

  /// True when it changed. The host sends what comes into view again.
  bool _hide(Object? channels) {
    final next = {if (channels is List) ...channels.whereType<int>()};
    if (next.length == _hidden.length && next.containsAll(_hidden)) return false;
    _hidden = next;
    next.forEach(params.remove);
    next.forEach(knownValues.remove);
    next.forEach(_kept.remove);
    if (topology.isEmpty) {
      strips = _strips;
    } else {
      _layOut();
    }
    return true;
  }

  List<GuardedProcessorTargets>? guardedProcessorTargets;
  List<double> meters = [];
  List<String> get outputMeterTargets => _outputMeterTargets;
  List<String> _outputMeterTargets = const [];
  Set<String> _outputMeterTargetSet = const {};
  set outputMeterTargets(List<String> targets) {
    _outputMeterTargets = targets;
    _outputMeterTargetSet = targets.toSet();
  }

  final _outputTelemetry = OutputMeterTelemetry();

  /// Scalar strip levels for one shell poll, in the current topology order.
  /// Resolve membership once and use the known flat-meter indices rather than
  /// scanning the topology and allocating a mono OutputMeterVm for every strip.
  List<double> stripMeterPeaks() {
    final targets = _outputMeterTargetSet;
    final now = connected && targets.isNotEmpty ? steadyNow() : null;
    final peaks = List<double>.filled(strips.length, double.nan);
    for (var i = 0; i < strips.length; i++) {
      if (now != null && targets.contains(strips[i].key)) {
        final sample = _outputTelemetry.samples[strips[i].key];
        if (sample != null && sample.isFreshAt(now) && sample.meter.available) {
          peaks[i] = sample.meter.peak;
          continue;
        }
      }
      // Preserve the strip display's existing flat fallback, including when
      // target telemetry is stale or unavailable. Missing levels stay NaN.
      final level = _flatLevel(strips[i], i);
      if (level != null) peaks[i] = level;
    }
    return peaks;
  }

  OutputMeterVm outputMeter(String target) {
    if (!connected) return const OutputMeterVm();
    if (_outputMeterTargetSet.contains(target)) {
      final sample = _outputTelemetry.samples[target];
      return sample != null && sample.isFresh
          ? sample.meter
          : const OutputMeterVm();
    }
    // Existing flat topology meters remain the fallback for other providers.
    final index = strips.indexWhere((strip) => strip.key == target);
    final level = index < 0 ? null : _flatLevel(strips[index], index);
    return level == null
        ? const OutputMeterVm()
        : OutputMeterVm(levels: [level]);
  }

  /// The levels go by the places of all strips, also those not shown here.
  double? _flatLevel(Strip strip, int place) {
    final index = _hidden.isEmpty ? place : strip.ch;
    return index < meters.length && meters[index].isFinite
        ? meters[index].clamp(0.0, 1.0)
        : null;
  }

  List<Map<String, dynamic>> topology = [];

  /// The strips of the [topology], with what is known of each.
  void _layOut() {
    final previous = {for (final strip in strips) strip.key: strip};
    strips = [
      for (final f in topology)
        for (var i = 0; i < ((f['count'] as num?)?.toInt() ?? 0); i++)
          (() {
            final ch = ((f['first'] as num?)?.toInt() ?? 0) + i;
            final keys = f['strip_keys'] as List?;
            final key = keys != null && i < keys.length
                ? keys[i] as String
                : '${f['key']}/${(i + 1).toString().padLeft(2, '0')}';
            return previous[key] ??
                Strip(
                  ch: ch,
                  key: key,
                  name:
                      '${f['name_prefix'] ?? f['label'] ?? 'CH'}${i + 1}',
                  fader: 0,
                  muted: false,
                );
          })(),
    ];
    for (final entry in params.entries.toList()) {
      _applyStripValues(entry.key, entry.value, again: true);
    }
  }

  (Map<String, dynamic>, int)? _seatOf(Strip strip) {
    for (final family in topology) {
      final first = family['first'], count = family['count'];
      if (first is! num || count is! num) continue;
      final offset = strip.ch - first.toInt();
      if (offset < 0 || offset >= count) continue;
      final keys = family['strip_keys'];
      if (keys is List &&
          (offset >= keys.length || keys[offset] != strip.key)) {
        continue;
      }
      return (family, offset);
    }
    return null;
  }

  /// Which strip this is, whatever its name: "Bus 4".
  String placeOf(Strip strip) {
    final seat = _seatOf(strip);
    return (seat == null ? null : stripPlace(seat.$1, seat.$2)) ??
        plainKey(strip.key);
  }

  String placeOfKey(String key) {
    final strip = strips.where((s) => s.key == key).firstOrNull;
    return strip == null ? plainKey(key) : placeOf(strip);
  }

  /// The name that a person gave this strip. Empty when it only has the one
  /// that says which strip it is. [name] is another one reported for it.
  String givenName(Strip strip, [String? name]) {
    final said = (name ?? strip.name).trim();
    final seat = _seatOf(strip);
    final factory = seat == null
        ? sameStripName(said, strip.key)
        : isFactoryStripName(said, strip.key, seat.$1, seat.$2);
    return factory ? '' : said;
  }

  /// What lists, dialogs and strips call it.
  String stripName(Strip strip) {
    final given = givenName(strip);
    return given.isEmpty ? placeOf(strip) : given;
  }

  /// Strips of [family] this model has a connector for, counted from the
  /// first. Every strip when the provider reports no limit.
  static int connectedCount(Map<String, dynamic> family) =>
      ((family['connected'] ?? family['count']) as num?)?.toInt() ?? 0;

  /// False for a channel the mixer keeps in its memory but has no input for.
  bool hasConnector(int ch) {
    for (final family in topology) {
      final first = (family['first'] as num?)?.toInt() ?? 0;
      final count = (family['count'] as num?)?.toInt() ?? 0;
      if (ch >= first && ch < first + count) {
        return ch < first + connectedCount(family);
      }
    }
    return true;
  }

  /// False for an output that the mixer reports no level for.
  bool hasOutputMeter(String target) =>
      _outputMeterTargetSet.contains(target) ||
      switch (strips.where((strip) => strip.key == target).firstOrNull) {
        final strip? => hasMeter(strip.ch),
        null => _outputMeterTargetSet.isEmpty,
      };

  /// False for a strip that the mixer reports no level for.
  bool hasMeter(int ch) {
    for (final family in topology) {
      final first = (family['first'] as num?)?.toInt() ?? 0;
      final count = (family['count'] as num?)?.toInt() ?? 0;
      if (ch >= first && ch < first + count) {
        return ch < first + ((family['metered'] as num?)?.toInt() ?? count);
      }
    }
    return true;
  }

  /// Whether the level of a strip is read after its preamp and before its
  /// fader. False where the mixer does not say so.
  bool metersInput(int ch) => topology.any((family) {
    final first = (family['first'] as num?)?.toInt() ?? 0;
    final count = (family['count'] as num?)?.toInt() ?? 0;
    return family['input_level'] == true && ch >= first && ch < first + count;
  });

  List<List<int>> stereoPairs = const [];
  bool inputLinkPreview = false;
  List<SetupAction> setupActions = const [];
  Map<String, dynamic> routingCaps = {};
  List<Map<String, dynamic>> fxTypes = [];
  bool fxStateControls = false;
  bool fxFixedTypes = false;
  String? clearSoloScope;
  String linkIp = '';
  String model = '';

  /// The name set on the console, when it reports one.
  String consoleName = '';
  String firmware = '';
  int sampleRate = 0;
  int clientCount = 0;

  /// The strip that another device selected last, and how often one did.
  String? selectedElsewhere;
  int selectedRevision = 0;

  /// Whether the host passes on what is selected here.
  bool canLeadSelection = false;
  List<String> writers = [];

  // Extended R2 surface (all optional; absent until the engine sends them).
  double? mainFader;
  bool? mainMuted;
  Set<int> solos = {};
  // Button taps optimistically update solos. Follow uses received values only.
  final Map<int, bool> _observedSolos = {};
  bool? observedSolo(int ch) =>
      valueKnown(ch, 'solo') ? _observedSolos[ch] : null;
  Map<int, Map<String, Object>> params = {};
  Map<String, List<double>> taps = {}; // tap name -> levels
  Map<int, List<double>> spectrum = {}; // legacy demo magnitudes only
  AudioSpectrumFrame? audioSpectrum;
  int? _audioSpectrumEpoch;
  int? _retiredSelectorEpoch;

  /// Clear presentation without forgetting the source epoch watermark.
  void clearAudioSpectrum() {
    audioSpectrum = null;
  }

  bool dynamicsMetersSupported = false;

  /// The host reads the faders on screen first, and which ones it was told.
  bool shownFirst = false;
  String? shownStrips;

  /// The mixer has controls of its own to browse.
  bool consoleControls = false;

  /// What a page for monitor, talkback, oscillator and player shows.
  MonitorPageCaps monitorPage = MonitorPageCaps.none;
  Set<int>? dynamicsMeterChannels;
  Map<int, Map<String, double>> dynamicsMeters = {};
  Map<int, double> grGate = {};
  Map<int, double> grComp = {};
  final _meterClock = Stopwatch()..start();
  int _levelsAt = 0;
  int _dynamicsAt = 0;
  final _reductionAt = <int, int>{};
  final _tapAt = <String, int>{};

  // Partial rows stay partial; a missing processor is never set to zero.
  void _acceptReduction(int ch, double? gate, double? comp) {
    bool valid(double? v) => v != null && v.isFinite && v >= 0;
    if (ch < 0 || !valid(gate) && !valid(comp)) return;
    if (valid(gate)) grGate[ch] = gate!;
    if (valid(comp)) grComp[ch] = comp!;
    _reductionAt[ch] = _meterClock.elapsedMilliseconds;
  }

  /// Flat and GR frames carry no source timestamp. Expire each stream from
  /// its last actual delivery, including when unrelated traffic continues.
  void expireMeterSamples() {
    final cutoff = _meterClock.elapsedMilliseconds -
        OutputMeterSample.maxAge.inMilliseconds;
    if (_levelsAt <= cutoff) meters.clear();
    if (_dynamicsAt <= cutoff) dynamicsMeters.clear();
    _reductionAt.removeWhere((ch, at) {
      if (at > cutoff) return false;
      grGate.remove(ch);
      grComp.remove(ch);
      return true;
    });
    _tapAt.removeWhere((tap, at) {
      if (at > cutoff) return false;
      taps.remove(tap);
      return true;
    });
  }

  /// The mixer is about to be gone, and no level may stay as if it were live.
  void dropMeterSamples() => _clearMeterSamples();

  void _clearMeterSamples() {
    meters = [];
    taps.clear();
    _tapAt.clear();
    _outputTelemetry.reset();
    dynamicsMeters.clear();
    grGate.clear();
    grComp.clear();
    _reductionAt.clear();
  }

  final Map<int, double> automixGain = {};
  final Map<int, DateTime> _automixGainAt = {};

  double? freshAutomixGain(int ch) {
    final at = _automixGainAt[ch];
    if (!connected ||
        at == null ||
        steadyNow().difference(at).inMilliseconds >= 500) {
      return null;
    }
    return automixGain[ch];
  }

  Map<int, double> busFaders = {};
  Map<int, bool> busMuted = {};
  Map<int, double> subgroupFaders = {};
  Map<int, bool> subgroupMuted = {};
  Map<int, bool> muteGroups = {};
  final Map<int, String> muteGroupNames = {};
  final Map<int, GroupMuteSources> _groupMutes = {};
  GroupMuteSources? groupMutesOf(int ch) => connected ? _groupMutes[ch] : null;

  String muteGroupLabel(int group) {
    final name = muteGroupNames[group]?.trim();
    return name == null || name.isEmpty ? '${group + 1}' : name;
  }

  Map<String, bool> subgroupAssign = {};
  Map<String, bool> muteGroupAssign = {};
  Map<int, String> locks = {};

  /// Locks of devices with limited access, which full access can take over.
  /// Empty from an older host.
  Set<int> limitedLocks = const {};
  LocalLibraryStatus? localLibrary;
  int _localLibraryRevision = 0;

  /// Called for engine attachment only, never for desk or channel changes.
  void resetLocalLibraryStatus() {
    localLibrary = null;
    _localLibraryRevision = 0;
  }

  void invalidateLocalLibraryStatus(int revision) {
    if (revision > _localLibraryRevision) _localLibraryRevision = revision;
    if (localLibrary != null && localLibrary!.revision < revision) {
      localLibrary = null;
    }
  }

  List<SceneEntry> scenes = [];
  Map<String, List<String>> shows = {};

  /// Keys of the strips that a recall leaves as they are, by show.
  Map<String, Set<String>> protectedStrips = {};
  NativeSnapshotsVm? _nativeSnapshots;
  NativeSnapshotsVm? _nativeSnapshotsCaps;

  NativeSnapshotsVm get nativeSnapshots {
    if (driver == 'sim') {
      return const NativeSnapshotsVm.unsupported(driver: 'sim');
    }
    if (_nativeSnapshots != null) return _nativeSnapshots!;
    final caps = _nativeSnapshotsCaps;
    return caps?.supported == true
        ? caps!.waiting(connected: connected)
        : caps ?? NativeSnapshotsVm.unknown(driver: driver);
  }

  List<FxSlot> fx = [];
  List<Map<String, dynamic>> routing = [];
  Map<String, List<String>> _sourceSockets = const {};

  /// The name of an input source, with the socket that feeds it if known.
  String withSocket(String name, String group, int index) {
    final sockets = _sourceSockets[group] ?? const [];
    final socket = index > 0 && index <= sockets.length ? sockets[index - 1] : '';
    return socket.isEmpty ? name : '$name · $socket';
  }

  List<Map<String, dynamic>> factoryProcessorPresets = const [];
  List<DeviceEntry> devices = [];
  List<ServerEntry> servers = [];
  String? serverDiscoveryRequest;
  String? serverDiscoveryError;
  String linkState = '';

  /// The connected mixer has not answered for about two seconds. The connection
  /// goes on: this ends with the next answer, or the connection is lost.
  bool mixerSilent = false;

  /// The engine slept, and reads the levels again.
  bool unread = false;

  /// Counts the answers to what this client said about itself.
  int hellos = 0;

  /// Empty where the host does not tell it.
  String engineVersion = '';
  String linkName = '';
  String error = '';

  /// Latest explicitly correlated discovery/refresh completion. Parents match
  /// request_id; unrelated or old operations cannot complete their spinner.
  Map<String, dynamic>? deviceOperationComplete;
  ProviderDiagnostics? providerDiagnostics;
  MixerCheck? mixerCheck;
  final Map<String, Map<String, dynamic>> consoleControlNodes = {};
  final Map<String, Map<String, dynamic>> consoleControlResults = {};

  // Incremented when a desk session ends, including same-driver reconnects.
  int session = 0;
  int? _syncEpoch;
  bool _waitingForEpochDriver = false;
  int? get syncEpoch => _syncEpoch;
  int nativeProofRevision = 0;
  bool inputProcessorGuard = false;
  bool channelProcessingGuard = false;

  /// The optional functions of the mixer. Null when the host does not say.
  Set<String>? functions;

  /// How many effect slots the mixer has.
  int fxSlotCount = 0;

  /// Some mixers tell their effects as controls and have no slot list.
  bool get fxAsControls => destinationControls.any(
      (control) => control.surface == 'fx' && control.id == 'algorithm');

  /// A host from before it told its version. It has no optional functions.
  bool _oldHost = false;

  /// Whether the mixer has this optional function. What it lacks is not shown.
  bool offers(String function) => functions?.contains(function) ?? !_oldHost;
  final Map<int, Set<String>> knownValues = {};

  bool valueKnown(int ch, String field) =>
      knownValues[ch]?.contains(field == 'muted' ? 'mute' : field) ?? false;

  // A console setting can change anything, so the engine reads all values
  // again. Those of before stay on the screen until their new one arrives.
  // What is still in here when everything was read does not exist any more.
  Map<int, Set<String>> _kept = {};
  Set<(String, Object)> _keptShared = {};
  Map<int, FxSlot> _keptFx = {};

  /// The rack as the engine sent it, without values of before.
  List<FxSlot> _readFx = [];

  /// The masters and groups that have a map of their own.
  Map<String, Map<Object, Object>> get _sharedValues => {
    'bus fader': busFaders,
    'bus mute': busMuted,
    'subgroup fader': subgroupFaders,
    'subgroup mute': subgroupMuted,
    'subgroup member': subgroupAssign,
    'mute group': muteGroups,
    'mute group name': muteGroupNames,
    'mute group member': muteGroupAssign,
  };

  /// Whether this value is from before a console setting changed.
  bool valueKept(int ch, String field) =>
      _kept[ch]?.contains(field == 'muted' ? 'mute' : field) ?? false;

  /// Known, and read since the last console setting. A step over several
  /// controls, where the engine does not compare each one, needs this.
  bool valueCurrent(int ch, String field) =>
      valueKnown(ch, field) && !valueKept(ch, field);

  List<(int, String)> _gone = const [];

  /// The strip values that left the screen since the last call.
  List<(int, String)> takeGone() {
    final gone = _gone;
    _gone = const [];
    return gone;
  }

  void _keepValues() {
    _kept = {
      for (final MapEntry(:key, :value) in knownValues.entries)
        key: {...value},
    };
    _keptShared = {
      if (mainFader != null) ('main fader', 0),
      if (mainMuted != null) ('main mute', 0),
      for (final MapEntry(key: name, value: values) in _sharedValues.entries)
        for (final key in values.keys) (name, key),
    };
    _keptFx = {for (final slot in fx) slot.slot: slot};
    _readFx = [];
  }

  /// Takes the values of before that did not come again off the screen.
  bool _dropKept() {
    final changed =
        _kept.values.any((fields) => fields.isNotEmpty) ||
        _keptShared.isNotEmpty ||
        _keptFx.isNotEmpty;
    final gone = [
      for (final MapEntry(key: ch, value: fields) in _kept.entries)
        for (final field in fields) (ch, field),
    ];
    _gone = [..._gone, ...gone];
    for (final (ch, field) in gone) {
      knownValues[ch]?.remove(field);
      params[ch]?.remove(field);
      if (field == 'mute') params[ch]?.remove('muted');
      if (field == 'solo') {
        solos.remove(ch);
        _observedSolos.remove(ch);
      }
    }
    final shared = _sharedValues;
    for (final (name, key) in _keptShared) {
      if (name == 'main fader') mainFader = null;
      _readMasterFaders.remove((name, key));
      if (name == 'main mute') mainMuted = null;
      shared[name]?.remove(key);
    }
    if (_keptFx.isNotEmpty) fx = _readFx;
    _forgetKept();
    return changed;
  }

  void _forgetKept() {
    _kept = {};
    _keptShared = {};
    _keptFx = {};
    _readFx = [];
  }

  /// What a slot shows while the rack is read again: the effect of before until
  /// the engine names the present one, then its values as they come in.
  FxSlot _shownFx(FxSlot read) {
    final before = _keptFx[read.slot];
    if (before == null || read.guarded) return read;
    final unread = read.type.isEmpty || read.type == '-';
    if (!unread && read.type != before.type) {
      _keptFx.remove(read.slot);
      return read;
    }
    return FxSlot(
      slot: read.slot,
      type: before.type,
      on: read.on,
      level: read.level,
      returnMeter: read.returnMeter,
      controlTarget: read.controlTarget,
      bypass: read.bypass,
      returnLabel: read.returnLabel,
      kept: unread,
      params: {...before.params, ...read.params},
    );
  }

  void _noteKnown(int ch, Iterable<String> fields) {
    knownValues
        .putIfAbsent(ch, () => {})
        .addAll(fields.map((field) => field == 'muted' ? 'mute' : field));
  }

  bool capsReady = false;
  int busCount = 0;
  int muteGroupCount = 0;
  int subgroupCount = 0;
  Set<String> supportedParams = {};

  /// Full advertised catalogue rows; availability is separate from hydration.
  Map<String, Map<String, dynamic>> parameterMetadata = {};
  List<FxPreset> factoryFxPresets = const [];
  Set<String> fxResetTargets = const {};
  List<DestinationControlVm> destinationControls = const [];

  /// Whether [destinationControls] is the list that changes build on.
  bool _destinationsWhole = false;
  bool _destinationsAsked = false;

  /// Set when the whole list is needed again. Only one request goes out until
  /// a list was accepted.
  bool destinationsWanted = false;

  void _wantDestinations() {
    if (_destinationsAsked) return;
    _destinationsAsked = destinationsWanted = true;
  }

  List<OutputRelationship> outputRelationships = const [];
  bool outputRelationshipsValid = true;

  bool get connected =>
      driver == 'sim' ? strips.isNotEmpty : linkState == 'connected';

  /// Discard values before a new connection, even to the same driver/IP.
  void resetSession() => _resetDesk();

  void _acceptDriver(String next) {
    if (next != driver) {
      // A provider snapshot may reach us after sync_epoch but before
      // state/caps. It has already passed the new epoch check, and the
      // next identical snapshot will be suppressed by the engine.
      final keep = _waitingForEpochDriver;
      final controls = destinationControls;
      final whole = _destinationsWhole;
      final relationships = outputRelationships;
      final relationshipsValid = outputRelationshipsValid;
      final factories = factoryFxPresets;
      final resetTargets = fxResetTargets;
      _resetDesk();
      if (keep) {
        destinationControls = controls;
        _destinationsWhole = whole;
        outputRelationships = relationships;
        outputRelationshipsValid = relationshipsValid;
        factoryFxPresets = factories;
        fxResetTargets = resetTargets;
      }
      driver = next;
    }
    _waitingForEpochDriver = false;
  }

  void _resetDesk() {
    _waitingForEpochDriver = false;
    _forgetKept();
    _gone = const [];
    session++;
    _nativeSnapshots = null;
    _nativeSnapshotsCaps = null;
    providerDiagnostics = null;
    mixerCheck = null;
    consoleControlNodes.clear();
    consoleControlResults.clear();
    knownValues.clear();
    capsReady = false;
    inputProcessorGuard = false;
    guardedProcessorTargets = null;
    channelProcessingGuard = false;
    functions = null;
    fxSlotCount = 0;
    supportedParams.clear();
    parameterMetadata = {};
    factoryProcessorPresets = const [];
    destinationControls = const [];
    _destinationsWhole = _destinationsAsked = destinationsWanted = false;
    outputRelationships = const [];
    outputRelationshipsValid = true;
    factoryFxPresets = const [];
    fxResetTargets = const {};
    strips = [];
    topology = [];
    stereoPairs = const [];
    inputLinkPreview = false;
    setupActions = const [];
    routingCaps = {};
    fxTypes = [];
    fxStateControls = false;
    fxFixedTypes = false;
    clearSoloScope = null;
    _clearMeterSamples();
    outputMeterTargets = const [];
    params.clear();
    spectrum.clear();
    audioSpectrum = null;
    _audioSpectrumEpoch = null;
    _retiredSelectorEpoch = null;
    dynamicsMetersSupported = false;
    shownFirst = false;
    shownStrips = null;
    consoleControls = false;
    monitorPage = MonitorPageCaps.none;
    dynamicsMeterChannels = null;
    automixGain.clear();
    _automixGainAt.clear();
    _clearMasterValues();
    subgroupAssign.clear();
    muteGroupAssign.clear();
    muteGroups.clear();
    muteGroupNames.clear();
    _groupMutes.clear();
    busCount = 0;
    muteGroupCount = 0;
    subgroupCount = 0;
    solos.clear();
    _observedSolos.clear();
    locks.clear();
    limitedLocks = const {};
    fx = [];
    routing = [];
    _sourceSockets = const {};
    linkState = '';
    mixerSilent = false;
    unread = false;
    linkName = '';
    linkIp = '';
    model = '';
    consoleName = '';
    firmware = '';
    error = '';
  }

  /// The master faders as the mixer had them last.
  final _readMasterFaders = <(String, Object), double>{};

  /// Takes back the master faders that were moved here and not confirmed.
  void restoreMasterFaders() {
    for (final MapEntry(key: (name, key), :value)
        in _readMasterFaders.entries) {
      if (name == 'main fader') {
        mainFader = value;
      } else {
        _sharedValues[name]?[key] = value;
      }
    }
  }

  void _masterRead(String family, int index, Object? fader, Object? mute) {
    if (fader is num) {
      _keptShared.remove(('$family fader', index));
      _readMasterFaders[('$family fader', index)] = fader.toDouble();
    }
    if (mute is bool) _keptShared.remove(('$family mute', index));
  }

  void _clearMasterValues() {
    _readMasterFaders.clear();
    mainFader = null;
    mainMuted = null;
    busFaders.clear();
    busMuted.clear();
    subgroupFaders.clear();
    subgroupMuted.clear();
    // A later caps or state frame reapplies cached strip aliases.
    for (final family in topology) {
      if (family['kind'] != 'main' && family['kind'] != 'bus') continue;
      final first = (family['first'] as num?)?.toInt();
      final count = (family['count'] as num?)?.toInt();
      if (first == null || count == null) continue;
      for (var ch = first; ch < first + count; ch++) {
        for (final field in const ['fader', 'mute', 'muted']) {
          knownValues[ch]?.remove(field);
          params[ch]?.remove(field);
        }
      }
    }
  }

  /// [again] when these are the values that are shown already, for new strips.
  void _applyStripValues(
    int ch,
    Map<String, Object> values, {
    bool again = false,
  }) {
    _noteKnown(ch, values.keys);
    if (!again) {
      final kept = _kept[ch];
      for (final field in values.keys) {
        kept?.remove(field == 'muted' ? 'mute' : field);
      }
    }
    params.putIfAbsent(ch, () => {}).addAll(values);
    final solo = values['solo'];
    if (solo is bool) {
      _observedSolos[ch] = solo;
      if (solo) {
        solos.add(ch);
      } else {
        solos.remove(ch);
      }
    }
    for (final strip in strips) {
      if (strip.ch != ch) continue;
      final fader = values['fader'];
      final mute = values['mute'] ?? values['muted'];
      final name = values['name'];
      if (fader is num) strip.fader = fader.toDouble();
      if (mute is bool) strip.muted = mute;
      if (name is String) strip.name = name;
      if (strip.key == 'main') {
        if (fader is num) mainFader = fader.toDouble();
        if (mute is bool) mainMuted = mute;
        if (!again) _masterRead('main', 0, fader, mute);
      }
    }
  }

  /// Take over a whole list. One that cannot be read leaves
  /// [_destinationsWhole] unset.
  bool _applyDestinations(Map<String, dynamic> e) {
    final epoch = e['epoch'];
    final rows = e['controls'];
    if (epoch is! int || epoch != _syncEpoch) return false;
    _destinationsWhole = false;
    final List<OutputRelationship> relationships;
    try {
      relationships = OutputRelationship.parseList(
        epoch,
        e.containsKey('output_relationships')
            ? e['output_relationships']
            : const [],
      );
    } on FormatException {
      final changed =
          outputRelationshipsValid ||
          outputRelationships.isNotEmpty ||
          destinationControls.isNotEmpty;
      outputRelationships = const [];
      outputRelationshipsValid = false;
      destinationControls = const [];
      return changed;
    }
    final relationshipsChanged =
        !outputRelationshipsValid ||
        relationships.length != outputRelationships.length ||
        !Iterable.generate(relationships.length)
            .every((i) => relationships[i] == outputRelationships[i]);
    outputRelationships = relationships;
    outputRelationshipsValid = true;
    if (rows is! List) return relationshipsChanged;
    final rawResetTargets = e['fx_reset_targets'] ?? const [];
    if (rawResetTargets is! List ||
        rawResetTargets.any((v) => v is! String || v.isEmpty)) {
      return relationshipsChanged;
    }
    final resetTargets = rawResetTargets.cast<String>().toSet();
    if (resetTargets.length != rawResetTargets.length) {
      return relationshipsChanged;
    }
    final factories = <FxPreset>[];
    final rawFactories = e['factory_fx_presets'] ?? const [];
    if (rawFactories is! List) return relationshipsChanged;
    try {
      for (final row in rawFactories) {
        if (row is! Map<String, dynamic>) return relationshipsChanged;
        factories.add(
          FxPreset.fromJson(row, factory: true, provider: driver),
        );
      }
    } on FormatException {
      return relationshipsChanged;
    }
    final controls = <DestinationControlVm>[];
    final seen = <(String, String)>{};
    var changed = rows.length != destinationControls.length;
    for (var i = 0; i < rows.length; i++) {
      final row = rows[i];
      if (row is! Map) return relationshipsChanged;
      final prior = i < destinationControls.length
          ? destinationControls[i]
          : null;
      final control = prior != null && prior.matchesDescriptor(epoch, row)
          ? prior
          : DestinationControlVm.fromJson(epoch, row);
      if (control == null || !seen.add((control.target, control.id))) {
        return relationshipsChanged;
      }
      if (!identical(prior, control)) changed = true;
      controls.add(control);
    }
    if (resetTargets.any(
      (target) => !controls.any(
        (c) =>
            c.target == target && c.surface == 'fx' && c.id == 'algorithm',
      ),
    )) {
      return relationshipsChanged;
    }
    final resetChanged =
        fxResetTargets.length != resetTargets.length ||
        !fxResetTargets.containsAll(resetTargets);
    fxResetTargets = Set.unmodifiable(resetTargets);
    factoryFxPresets = List.unmodifiable(factories);
    _destinationsWhole = true;
    _destinationsAsked = destinationsWanted = false;
    if (!relationshipsChanged && !resetChanged && !changed) return false;
    destinationControls = List.unmodifiable(controls);
    return true;
  }

  /// Apply one decoded Event frame. Returns true when the UI should rebuild.
  bool applyFrame(Map<String, dynamic> e) {
    switch (e['type']) {
      case 'console_controls':
      case 'console_control_result':
        final request = e['request_id'];
        if (request is! String ||
            e['epoch'] != _syncEpoch ||
            e['driver'] != driver) {
          return false;
        }
        final cache = e['type'] == 'console_controls'
            ? consoleControlNodes
            : consoleControlResults;
        cache[request] = Map<String, dynamic>.of(e);
        while (cache.length > 64) {
          cache.remove(cache.keys.first);
        }
        return true;
      case 'native_controls_invalidated':
        if (e['epoch'] != _syncEpoch) return false;
        nativeProofRevision++;
        consoleControlNodes.clear();
        // Everything stays on the screen. The engine sends all of it again, and
        // it checks a guarded change against its own reading.
        _keepValues();
        _destinationsWhole = _destinationsAsked = destinationsWanted = false;
        _outputTelemetry.reset();
        return true;
      case 'native_controls_read':
        return e['epoch'] == _syncEpoch && _dropKept();
      case 'load_progress':
        loadProgress = LoadProgress.read(e);
        return false;
      case 'sync_epoch':
        final epoch = (e['epoch'] as num?)?.toInt();
        if (epoch == null || epoch == _syncEpoch) return false;
        // A new client's first epoch terminates its initial state replay.
        // Only a later epoch invalidates state from an older connection.
        final hadEpoch = _syncEpoch != null;
        _syncEpoch = epoch;
        if (!hadEpoch) {
          // Initial attach publishes native observations before its epoch.
          // Preserve only observations belonging to that same replay.
          if (_nativeSnapshots != null && _nativeSnapshots!.epoch != epoch) {
            _nativeSnapshots = null;
            return true;
          }
          return false;
        }
        _resetDesk();
        // The load that ended was that of the older connection.
        if (loadProgress?.finished == true) loadProgress = null;
        _waitingForEpochDriver = true;
        return true;
      case 'you':
        final id = e['id'];
        if (id is! String || id.isEmpty || id == clientId) return false;
        clientId = id;
        canLeadSelection = false;
        return awaitClientPolicy();
      case 'hello':
        hellos++;
        if (e['version'] case final String version) engineVersion = version;
        _oldHost = engineVersion.isEmpty;
        // The full catalogue and any private policy precede this ack on
        // the host's ordered control lane, including on a legacy host.
        if (!_waitingForHello || !_hostStateSeen || !capsReady ||
            clientId.isEmpty || e['binary_meters'] is! bool) {
          return false;
        }
        _waitingForHello = false;
        // The rights come before this. A host that sent none has no roles, as
        // after going back to an older version.
        if (identical(_clientPolicy, ClientPolicy.pending)) {
          _policyAware = false;
          _clientPolicy = null;
          _hide(null);
        }
        return true;
      case 'client_policy':
        if (clientId.isEmpty || e['id'] != clientId) return false;
        _policyAware = true;
        canLeadSelection = e['allow_select'] == true;
        final hidden = _hide(e['hidden_strips']);
        final next = ClientPolicy.read(e);
        if (identical(_clientPolicy, next) || _clientPolicy?.sameAs(next) == true) {
          return hidden;
        }
        _clientPolicy = next;
        return true;
      case 'destination_controls':
        final changed = _applyDestinations(e);
        if (_syncEpoch != null &&
            e['epoch'] == _syncEpoch &&
            !_destinationsWhole) {
          _wantDestinations();
        }
        return changed;
      case 'destination_changes':
        final rows = e['rows'];
        if (e['epoch'] is! int || e['epoch'] != _syncEpoch || rows is! List) {
          return false;
        }
        final next = destinationControls.toList();
        var fits = _destinationsWhole && e['count'] == next.length;
        for (final row in rows) {
          if (!fits) break;
          fits = false;
          if (row case [final int at, final Map data]
              when at >= 0 && at < next.length) {
            final control = DestinationControlVm.fromJson(_syncEpoch!, data);
            if (control != null &&
                control.target == next[at].target &&
                control.id == next[at].id) {
              next[at] = control;
              fits = true;
            }
          }
        }
        if (fits) {
          destinationControls = List.unmodifiable(next);
          return true;
        }
        // Never show a value that may be an old one.
        _destinationsWhole = false;
        _wantDestinations();
        if (destinationControls.isEmpty) return false;
        destinationControls = const [];
        return true;
      case 'state':
        final nextDriver = e['driver'] as String? ?? driver;
        final before = (session, driver, _hostStateSeen);
        final targets = outputMeterTargets;
        _acceptDriver(nextDriver);
        outputMeterTargets = List.unmodifiable([
          for (final target in (e['output_meter_targets'] as List? ?? const []))
            if (target is String) target,
        ]);
        _outputTelemetry.samples.removeWhere(
          (key, _) => !outputMeterTargets.contains(key),
        );
        final raw = (e['strips'] as List?) ?? const [];
        // Hardware drivers publish geometry in caps and live values in
        // params. An empty legacy snapshot must not erase that surface.
        var same = before.$1 == session && before.$2 == driver;
        if (raw.isNotEmpty || topology.isEmpty) {
          final next = [
            for (final row in raw)
              if (row is Map<String, dynamic>) Strip.fromJson(row),
          ];
          same = same && next.length == strips.length;
          for (var i = 0; same && i < next.length; i++) {
            final a = strips[i], b = next[i];
            same = a.ch == b.ch && a.key == b.key && a.name == b.name;
          }
          if (!same) strips = next;
          // Snapshot values supersede older cached echoes. Keep unrelated
          // param-plane fields while hydrating the values actually present.
          for (final row in raw) {
            if (row is! Map || row['ch'] is! num) continue;
            final ch = (row['ch'] as num).toInt();
            _applyStripValues(ch, {
              if (row['fader'] is num) 'fader': row['fader'] as num,
              if ((row['muted'] ?? row['mute']) is bool)
                'mute': (row['muted'] ?? row['mute']) as bool,
              if (row['name'] is String) 'name': row['name'] as String,
            });
          }
          for (final entry in params.entries.toList()) {
            _applyStripValues(entry.key, entry.value, again: true);
          }
        }
        final mf = e['main_fader'];
        if (mf is num) {
          final read = mainFader = mf.toDouble().clamp(0.0, 1.0);
          _readMasterFaders[('main fader', 0)] = read;
        }
        if (_waitingForHello && clientId.isNotEmpty &&
            e['driver'] is String && e['strips'] is List) {
          _hostStateSeen = true;
        }
        // The engine sends a snapshot after every write. Levels and mutes ride
        // the strip notifiers; only another surface needs a rebuild.
        return !same ||
            before.$3 != _hostStateSeen ||
            targets.length != outputMeterTargets.length ||
            !targets.every(outputMeterTargets.contains);
      case 'param':
        final ch = (e['ch'] as num?)?.toInt();
        final field = e['field'] as String?;
        if (ch == null || field == null) return false;
        final v = e['value'];
        if (v is! String && v is! bool && v is! num) return false;
        _applyStripValues(ch, {field: v as Object});
        return true;
      case 'params':
        final ch = (e['ch'] as num?)?.toInt();
        final values = e['values'];
        if (ch == null || values is! Map) return false;
        _applyStripValues(ch, {
          for (final entry in values.entries)
            if (entry.key is String && entry.value != null)
              entry.key as String: entry.value as Object,
        });
        return true;
      case 'param_invalidated':
        final ch = (e['ch'] as num?)?.toInt();
        final fields = e['fields'];
        if (ch == null || fields is! List) return false;
        var changed = false;
        for (final field in fields.whereType<String>()) {
          // It is read again already, and shown until then.
          if (valueKept(ch, field)) continue;
          knownValues[ch]?.remove(field);
          params[ch]?.remove(field);
          changed = true;
        }
        return changed;
      case 'diagnostics':
        if (e['epoch'] != _syncEpoch || e['driver'] != driver) return false;
        final diagnostics = ProviderDiagnostics.fromFrame(e);
        if (diagnostics == null) return false;
        providerDiagnostics = diagnostics;
        return true;
      case 'mixer_check':
        final check = MixerCheck.fromFrame(e);
        if (check == null) return false;
        mixerCheck = check;
        return true;
      case 'device_operation_complete':
        deviceOperationComplete = Map<String, dynamic>.unmodifiable(e);
        return true;
      case 'caps':
        final nextDriver = e['driver'] as String? ?? driver;
        _acceptDriver(nextDriver);
        capsReady = true;
        final factory = e['factory_processor_presets'];
        factoryProcessorPresets = factory is List
            ? List.unmodifiable([
                for (final item in factory)
                  if (item is Map<String, dynamic>)
                    Map<String, dynamic>.unmodifiable(item),
              ])
            : const [];
        inputProcessorGuard = e['input_processor_guard'] == true;
        channelProcessingGuard = e['channel_processing_guard'] == true;
        final offered = e['functions'];
        // Left out while the mixer is away. What was known then stays.
        if (offered is List) {
          functions = Set.unmodifiable(offered.whereType<String>());
        }
        final nativeCaps = NativeSnapshotsVm.fromCaps(
          driver,
          e['native_snapshots'],
        );
        if (!nativeCaps.supported) _nativeSnapshots = null;
        _nativeSnapshotsCaps = nativeCaps;
        dynamicsMetersSupported = e['dynamics_meters'] == true;
        shownFirst = e['shown_first'] == true;
        // An older host does not say.
        consoleControls = e['console_controls'] != false;
        monitorPage = MonitorPageCaps.fromCaps(e['monitor_page']);
        final dynamicsChannels = e['dynamics_meter_channels'];
        dynamicsMeterChannels = dynamicsChannels is List
            ? dynamicsChannels.whereType<int>().where((ch) => ch >= 0).toSet()
            : null;
        final groups = e['groups'];
        clearSoloScope = groups is Map && groups['clear_solo_scope'] is String
            ? groups['clear_solo_scope'] as String
            : null;
        busCount = groups is Map ? (groups['buses'] as num?)?.toInt() ?? 0 : 0;
        muteGroupCount = groups is Map
            ? (groups['mute_groups'] as num?)?.toInt() ?? 0
            : 0;
        subgroupCount = groups is Map
            ? ((groups['subgroups'] as num?)?.toInt() ?? 0).clamp(0, 255)
            : 0;
        routingCaps = e['routing'] is Map<String, dynamic>
            ? e['routing'] as Map<String, dynamic>
            : {};
        // A plane names the sources once that all its destinations share.
        for (final plane in routingCaps['planes'] as List? ?? const []) {
          final shared = plane is Map ? plane['source_groups'] : null;
          if (shared is! List || shared.isEmpty) continue;
          for (final destination in plane['destinations'] as List? ?? const []) {
            if (destination is Map) destination['source_groups'] = shared;
          }
        }
        final types = e['fx'] is Map ? (e['fx'] as Map)['types'] : null;
        final slots = e['fx'] is Map ? (e['fx'] as Map)['slots'] : null;
        fxSlotCount = slots is num ? slots.toInt() : 0;
        fxStateControls =
            e['fx'] is Map && (e['fx'] as Map)['state_controls'] == true;
        fxFixedTypes =
            e['fx'] is Map && (e['fx'] as Map)['fixed_types'] == true;
        fxTypes = [
          for (final type in types is List ? types : const [])
            if (type is Map<String, dynamic>) type,
        ];
        final families = e['topology'];
        if (families is List) {
          topology = [
            for (final f in families)
              if (f is Map<String, dynamic>) f,
          ];
          _layOut();
        }
        // Absent means a legacy provider. A malformed advertised descriptor
        // denies every target, rather than falling back to legacy assumptions.
        if (!e.containsKey('guarded_processor_targets')) {
          guardedProcessorTargets = null;
        } else {
          final raw = e['guarded_processor_targets'];
          final known = _laidOut.map((strip) => strip.key).toSet();
          final seen = <String>{};
          final parsed = <GuardedProcessorTargets>[];
          var valid = raw is List;
          if (raw is List) {
            for (final item in raw) {
              if (item is! Map ||
                  item['processor'] is! String ||
                  (item['processor'] as String).isEmpty ||
                  !seen.add(item['processor'] as String) ||
                  item['strip_keys'] is! List) {
                valid = false;
                break;
              }
              final keys = item['strip_keys'] as List;
              if (keys.any(
                    (key) =>
                        key is! String || key.isEmpty || !known.contains(key),
                  ) ||
                  keys.toSet().length != keys.length) {
                valid = false;
                break;
              }
              parsed.add(
                GuardedProcessorTargets(
                  item['processor'] as String,
                  Set<String>.unmodifiable(keys.cast<String>()),
                ),
              );
            }
          }
          guardedProcessorTargets = valid
              ? List.unmodifiable(parsed)
              : const [];
        }
        final rawPairs = e['stereo_pairs'];
        final parsedPairs = <List<int>>[];
        final used = <int>{};
        var validPairs = rawPairs is List;
        if (rawPairs is List) {
          for (final pair in rawPairs) {
            if (pair is! List ||
                pair.length != 2 ||
                pair.any((v) => v is! int || v < 0) ||
                pair[0] == pair[1] ||
                pair.any(
                  (v) => used.contains(v) || !_laidOut.any((s) => s.ch == v),
                )) {
              validPairs = false;
              break;
            }
            used.addAll(pair.cast<int>());
            parsedPairs.add(List<int>.unmodifiable(pair.cast<int>()));
          }
        }
        stereoPairs = validPairs ? List.unmodifiable(parsedPairs) : const [];
        inputLinkPreview = validPairs && e['input_link_preview'] == true;
        final setup = e['setup_actions'];
        setupActions = List.unmodifiable([
          if (setup is List)
            for (final action in setup) ?SetupAction.parse(action),
        ]);
        final ps = e['params'];
        if (ps is List) {
          parameterMetadata = Map.unmodifiable({
            for (final p in ps)
              if (p is Map && p['id'] is String)
                p['id'] as String: Map<String, dynamic>.unmodifiable(
                  Map<String, dynamic>.from(p),
                ),
          });
          supportedParams = parameterMetadata.keys.toSet();
        }
        return true;
      case 'output_meters':
      case 'output_levels':
        _outputTelemetry.apply(
          e,
          epoch: _syncEpoch,
          targets: outputMeterTargets,
        );
        return false;
      case 'meters':
        final raw = (e['levels'] as List?) ?? const [];
        if (!connected && raw.isNotEmpty) return false;
        if (raw.any((v) => v is! num || !v.isFinite)) return false;
        meters = [for (final v in raw) (v as num).toDouble()];
        _levelsAt = _meterClock.elapsedMilliseconds;
        return false; // meter frames ride notifiers, never rebuild
      case 'audio_spectrum':
        final epoch = e['epoch'];
        if (epoch is! int ||
            epoch < 0 ||
            (_audioSpectrumEpoch != null && epoch < _audioSpectrumEpoch!)) {
          return false;
        }
        // A delayed solo frame can have a newer measurement number
        // while still referring to the retired selector. Shared analyzers
        // without a selector may resume within the same source epoch.
        final selector = e['selector_epoch'];
        if (selector is int && selector <= (_retiredSelectorEpoch ?? -1)) {
          return false;
        }
        _audioSpectrumEpoch = epoch;
        audioSpectrum = connected ? AudioSpectrumFrame.fromJson(e) : null;
        return false; // measured frames ride their own presentation notifier
      case 'spectrum':
        final ch = (e['ch'] as num?)?.toInt();
        final bins = e['bins'];
        if (ch == null || bins is! List) return false;
        spectrum[ch] = [for (final v in bins) ((v as num?) ?? 0.0).toDouble()];
        return false;
      case 'dynamics_meters':
        _dynamicsAt = _meterClock.elapsedMilliseconds;
        for (final ch in dynamicsMeters.keys) {
          grGate.remove(ch);
          grComp.remove(ch);
          _reductionAt.remove(ch);
        }
        dynamicsMeters.clear();
        for (final row in e['frames'] as List? ?? const []) {
          if (row is! Map || row['ch'] is! num) continue;
          final values = <String, double>{};
          for (final key in [
            'gate_in',
            'gate_reduction',
            'gate_out',
            'comp_in',
            'comp_reduction',
            'comp_out',
          ]) {
            final value = row[key];
            if (value is num &&
                value.isFinite &&
                (!key.endsWith('_reduction') || value >= 0)) {
              values[key] = value.toDouble();
            }
          }
          // Keep gate-only, comp-only and partial measured rows. Missing values
          // stay absent, including unsupported processors; never insert zeros.
          if (values.isEmpty) continue;
          final rawChannel = row['ch'] as num;
          if (!rawChannel.isFinite || rawChannel < 0 || rawChannel % 1 != 0) {
            continue;
          }
          final ch = rawChannel.toInt();
          dynamicsMeters[ch] = values;
          _acceptReduction(
            ch,
            values['gate_reduction'],
            values['comp_reduction'],
          );
        }
        return false;
      case 'automix_gain':
        if (e['epoch'] is! int || e['epoch'] != _syncEpoch) return false;
        final rawChannel = e['ch'];
        if (rawChannel is! num ||
            !rawChannel.isFinite ||
            rawChannel < 0 ||
            rawChannel % 1 != 0) {
          return false;
        }
        final ch = rawChannel.toInt();
        final a = e['db'];
        if (a is num && a.isFinite) {
          automixGain[ch] = a.toDouble();
          _automixGainAt[ch] = steadyNow();
        } else {
          automixGain.remove(ch);
          _automixGainAt.remove(ch);
        }
        return false;
      case 'automix_gain_batch':
        if (e['epoch'] is! int || e['epoch'] != _syncEpoch) return false;
        automixGain.clear();
        _automixGainAt.clear();
        final now = steadyNow();
        for (final row in e['rows'] as List? ?? const []) {
          if (row case [final int ch, final num db]
              when ch >= 0 && db.isFinite) {
            automixGain[ch] = db.toDouble();
            _automixGainAt[ch] = now;
          }
        }
        return false;
      case 'gr_batch':
        for (final row in e['rows'] as List? ?? const []) {
          if (row case [final int ch, final num gate, final num comp]) {
            _acceptReduction(ch, gate.toDouble(), comp.toDouble());
          }
        }
        return false;
      case 'gr':
        final ch = e['ch'];
        final g = e['gate'], c = e['comp'];
        if (ch is int && g is num && c is num) {
          _acceptReduction(ch, g.toDouble(), c.toDouble());
        }
        return false;
      case 'taps':
        final tap = e['tap'] as String?;
        final raw = e['levels'];
        if (tap == null || raw is! List) return false;
        if (!connected && raw.isNotEmpty) return false;
        taps[tap] = [for (final v in raw) ((v as num?) ?? 0.0).toDouble()];
        _tapAt[tap] = _meterClock.elapsedMilliseconds;
        return false;
      case 'bus':
        final b = (e['bus'] as num?)?.toInt();
        if (b == null) return false;
        final f = e['fader'], m = e['muted'];
        if (f is num) busFaders[b] = f.toDouble();
        if (m is bool) busMuted[b] = m;
        _masterRead('bus', b, f, m);
        return true;
      case 'subgroup':
        final g = (e['group'] as num?)?.toInt();
        if (g == null) return false;
        final f = e['fader'], m = e['muted'];
        if (f is num) subgroupFaders[g] = f.toDouble();
        if (m is bool) subgroupMuted[g] = m;
        _masterRead('subgroup', g, f, m);
        return true;
      case 'subgroup_assign':
        final ch = (e['ch'] as num?)?.toInt();
        final g = (e['group'] as num?)?.toInt();
        if (ch == null || g == null) return false;
        subgroupAssign['$ch:$g'] = (e['member'] as bool?) ?? false;
        _keptShared.remove(('subgroup member', '$ch:$g'));
        return true;
      case 'group_mutes':
        final epoch = e['epoch'];
        if (epoch is! int || epoch != _syncEpoch) return false;
        // A complete observation replaces every prior cause. Never infer
        // an effective mute from optimistic assignments or master writes.
        _groupMutes.clear();
        final rows = e['rows'];
        if (rows is! List) return true;
        final next = <int, GroupMuteSources>{};
        for (final row in rows) {
          if (row is! Map) return true;
          final ch = row['ch'], dcas = row['dcas'], groups = row['groups'];
          if (ch is! int ||
              ch < 0 ||
              next.containsKey(ch) ||
              dcas is! List ||
              groups is! List ||
              dcas.any((n) => n is! int || n < 0) ||
              groups.any((n) => n is! int || n < 0)) {
            return true;
          }
          next[ch] = (
            dcas: List<int>.unmodifiable(dcas),
            groups: List<int>.unmodifiable(groups),
          );
        }
        _groupMutes.addAll(next);
        return true;
      case 'mute_group':
        final g = e['group'];
        if (g is! int || g < 0 || g >= muteGroupCount) return false;
        final muted = e['muted'];
        _keptShared.remove(('mute group', g));
        if (muted is! bool) return muteGroups.remove(g) != null;
        if (muteGroups[g] == muted) return false;
        muteGroups[g] = muted;
        return true;
      case 'master':
        if (!applyMasterFrame(this, e)) return false;
        final [family, ...number] = (e['target'] as String).split('/');
        _masterRead(
          family,
          number.isEmpty ? 0 : int.parse(number.first) - 1,
          e['fader'],
          e['muted'],
        );
        return true;
      case 'mute_group_name':
        final g = (e['group'] as num?)?.toInt();
        final name = e['name'];
        if (g == null || g < 0 || g >= muteGroupCount || name is! String) {
          return false;
        }
        muteGroupNames[g] = name;
        _keptShared.remove(('mute group name', g));
        return true;
      case 'mute_group_assign':
        final ch = (e['ch'] as num?)?.toInt();
        final g = (e['group'] as num?)?.toInt();
        if (ch == null || g == null) return false;
        muteGroupAssign['$ch:$g'] = (e['member'] as bool?) ?? false;
        _keptShared.remove(('mute group member', '$ch:$g'));
        return true;
      case 'main':
        final f = e['fader'], m = e['muted'];
        if (f is num) mainFader = f.toDouble();
        if (m is bool) mainMuted = m;
        _masterRead('main', 0, f, m);
        return true;
      case 'solo':
        final ch = (e['ch'] as num?)?.toInt();
        final solo = e['soloed'];
        if (ch == null || solo is! bool) return false;
        _noteKnown(ch, ['solo']);
        _kept[ch]?.remove('solo');
        _observedSolos[ch] = solo;
        if (solo) {
          solos.add(ch);
        } else {
          solos.remove(ch);
        }
        return true;
      case 'local_library_status':
        final library = LocalLibraryStatus.fromJson(e);
        if (library == null || library.revision < _localLibraryRevision) {
          return false;
        }
        final changed = localLibrary != library;
        _localLibraryRevision = library.revision;
        localLibrary = library;
        return changed;
      case 'shows':
        shows = {
          for (final show in e['shows'] as List? ?? const [])
            if (show is Map && show['name'] is String)
              show['name'] as String: [
                for (final scene in show['scenes'] as List? ?? const [])
                  if (scene is Map && scene['name'] is String)
                    scene['name'] as String,
              ],
        };
        protectedStrips = {
          for (final show in e['shows'] as List? ?? const [])
            if (show case {'name': final String name, 'protected': final List keys})
              name: keys.whereType<String>().toSet(),
        };
        return true;
      case 'native_snapshots':
        final native = NativeSnapshotsVm.fromJson(e);
        if (native == null ||
            native.driver != driver ||
            (_syncEpoch != null && native.epoch != _syncEpoch)) {
          return false;
        }
        // Attach/resume send link before native reports. Ignore late live
        // observations after disconnect; only a new connected session may
        // establish them again. Epoch equality also rejects a late frame
        // from an earlier connection to the same driver.
        if (!connected &&
            (native.status == NativeSnapshotsStatus.ready ||
                native.status == NativeSnapshotsStatus.loading)) {
          return false;
        }
        if (driver == 'sim' && native.supported) return false;
        final before = nativeSnapshots;
        _nativeSnapshots = native;
        _nativeSnapshotsCaps = native.supported
            ? native.waiting(connected: connected)
            : NativeSnapshotsVm.unsupported(driver: driver);
        return nativeSnapshots != before;
      case 'scenes':
        final raw = (e['scenes'] as List?) ?? const [];
        scenes = [
          for (final s in raw)
            if (s is Map)
              SceneEntry(
                number: (s['number'] as num?)?.toInt() ?? 0,
                name: (s['name'] as String?) ?? '',
                current: (s['current'] as bool?) ?? false,
              ),
        ];
        return true;
      case 'fx':
        final raw = (e['slots'] as List?) ?? const [];
        _readFx = [
          for (final s in raw)
            if (s is Map)
              FxSlot(
                slot: (s['slot'] as num?)?.toInt() ?? 0,
                guard: s['guard'],
                type: (s['type'] as String?) ?? '',
                on: (s['on'] as bool?) ?? true,
                bypass: s['bypass'] as bool? ?? false,
                returnLabel: s['ret_label'] as String? ?? '',
                level: (s['level'] as num?)?.toDouble() ?? double.nan,
                // Rack edits are sparse. Prefer the provider's live meter
                // over the level held in this control snapshot.
                returnMeter: s['return_meter'] as String?,
                controlTarget: s['control_target'] as String?,
                params: s['params'] is Map
                    ? {
                        for (final kv in (s['params'] as Map).entries)
                          if (kv.key is String && kv.value is num)
                            kv.key as String: (kv.value as num).toDouble(),
                      }
                    : null,
              ),
        ];
        fx = _readFx.map(_shownFx).toList();
        return true;
      case 'routing':
        final rows = e.containsKey('destinations')
            ? e['destinations']
            : e['patches'];
        final raw = rows is List ? rows : const [];
        routing = [
          for (final p in raw)
            if (p is Map)
              {for (final kv in p.entries) kv.key.toString(): kv.value},
        ];
        final sockets = e['sockets'];
        _sourceSockets = {
          if (sockets is Map)
            for (final MapEntry(:key, :value) in sockets.entries)
              if (value is List) '$key': [for (final name in value) '$name'],
        };
        return true;
      case 'servers':
        if (e['request_id'] != serverDiscoveryRequest) return false;
        final raw = e['list'];
        final found = <String, ServerEntry>{};
        if (raw is List) {
          for (final node in raw.whereType<Map>()) {
            final server = ServerEntry.fromMap(node);
            if (server != null) found[server.url] = server;
          }
        }
        servers = found.values.toList();
        serverDiscoveryError = switch (e['error']) {
          final String error => plainError(error),
          _ => null,
        };
        return true;
      case 'devices':
        final raw = (e['list'] as List?) ?? const [];
        for (final d in raw.whereType<Map>()) {
          if (d['model'] case final String model) {
            ModelNames.learn(model, d['model_name']);
          }
        }
        devices = [
          for (final d in raw)
            if (d is Map && d['id'] is String)
              DeviceEntry(
                id: d['id'] as String,
                name: (d['name'] as String?) ?? d['id'] as String,
                state: (d['state'] as String?) ?? '',
                ip: d['ip'] as String? ?? '',
                model: d['model'] as String? ?? '',
                firmware: d['fw'] as String? ?? '',
              ),
        ];
        return true;
      case 'info':
        // A mixer that knows its model at once sends it before its first
        // state, which would clear it again.
        if (e['driver'] case final String next when _waitingForEpochDriver) {
          _acceptDriver(next);
        }
        model = e['model'] as String? ?? model;
        ModelNames.learn(model, e['model_name']);
        // A later read that found no name does not make this another mixer.
        if (e['console_name'] case final String name when name.isNotEmpty) {
          consoleName = name;
        }
        firmware = e['firmware'] as String? ?? firmware;
        sampleRate = (e['sample_rate'] as num?)?.toInt() ?? sampleRate;
        return true;
      case 'clients':
        clientCount = (e['count'] as num?)?.toInt() ?? 0;
        writers = [
          for (final w in e['writers'] as List? ?? const [])
            if (w is String) w,
        ];
        return true;
      case 'link':
        // A recovered transport has no proof of the master's current
        // setting. Discard both pre-loss and mid-outage display samples.
        if (linkState == 'reconnecting' || e['state'] == 'reconnecting') {
          _clearMasterValues();
          _retiredSelectorEpoch = _audioSpectrumEpoch;
          clearAudioSpectrum();
        }
        if (linkState == 'connected' && e['state'] != 'connected') {
          // Invalidate pending edits/dialog targets as soon as control health
          // is lost, before an optional reconnect establishes its new epoch.
          session++;
        }
        final before = (linkIp, linkState, linkName, mixerSilent, prepared);
        linkIp = e['ip'] as String? ?? '';
        linkState = (e['state'] as String?) ?? linkState;
        prepared = e['offline'] == true;
        mixerSilent = linkState == 'connected' && e['silent'] == true;
        unread = linkState == 'connected' && e['unread'] == true;
        if (linkState != 'connected') {
          _dropKept();
          loadProgress = null;
          _nativeSnapshots = null;
          if (!connected) _clearMeterSamples();
        }
        linkName = (e['name'] as String?) ?? linkName;
        // The engine repeats this with a fresh round trip every two seconds.
        return before !=
            (linkIp, linkState, linkName, mixerSilent, prepared);
      case 'strip_selected':
        final key = e['key'];
        if (key is! String) return false;
        selectedElsewhere = key;
        selectedRevision++;
        return true;
      case 'locks':
        final holds = e['holds'];
        if (holds is! Map) return false;
        final before = locks;
        locks = {
          for (final kv in holds.entries)
            if (int.tryParse(kv.key.toString()) != null && kv.value is String)
              int.parse(kv.key.toString()): kv.value as String,
        };
        // The list for these comes a moment later. Until then it is known for
        // the locks that nobody else took.
        limitedLocks = {
          for (final ch in limitedLocks)
            if (locks[ch] != null && locks[ch] == before[ch]) ch,
        };
        return true;
      case 'limited_locks':
        limitedLocks = {
          for (final ch in e['chs'] as List? ?? const [])
            if (ch is int) ch,
        };
        return true;
      case 'offline_diff':
        return true;
      case 'error':
        final message = e['message'] as String?;
        // The app replaced this attempt itself, by a newer one or a cancel.
        if (message?.startsWith('Connection command superseded') == true) {
          return false;
        }
        // Only a host that is older than this app does not know a command.
        error = message?.startsWith('unknown cmd') == true
            ? 'Update OpenFader on the computer to use this.'
            : message ?? error;
        return true;
      default:
        return false;
    }
  }

  /// Apply one decoded BINARY frame (meters/GR/taps). Never rebuilds.
  void applyBinary(BinaryFrame f) {
    if (f.kind == 'outputs') {
      applyFrame(f.outputs);
      return;
    }
    if (!connected && (f.kind == 'gr' || f.levels.isNotEmpty)) return;
    switch (f.kind) {
      case 'meters':
        meters = List.of(f.levels);
        _levelsAt = _meterClock.elapsedMilliseconds;
        break;
      case 'gr':
        for (final (ch, gate, comp) in f.reductions) {
          _acceptReduction(ch, gate, comp);
        }
        break;
      case 'taps':
        taps[f.tap] = List.of(f.levels);
        _tapAt[f.tap] = _meterClock.elapsedMilliseconds;
        break;
    }
  }
}
