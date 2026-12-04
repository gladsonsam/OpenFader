// Cmd builders (client -> engine) and Event parsers (engine -> client).
// Same wire protocol as the WS relay (`openfader_engine::protocol`);
// unknown event types are ignored for interop.
export 'engine_protocol.dart';

import 'dart:typed_data';

import 'core/master_updates.dart';
import 'core/provider_diagnostics.dart';

import 'core/output_meters.dart';
import 'core/local_library.dart';
import 'core/destination_controls.dart';
import 'core/output_relationships.dart';
import 'core/fx_presets.dart';
export 'core/local_library.dart';
export 'core/destination_controls.dart';
export 'core/output_relationships.dart';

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

  const NativeSnapshotsVm.unknown({this.driver = ''})
    : complete = false,
      error = null,
      epoch = null,
      supported = false,
      readOnly = false,
      status = NativeSnapshotsStatus.unknown,
      slots = const [],
      current = null;

  const NativeSnapshotsVm.unsupported({this.driver = ''})
    : complete = false,
      error = null,
      epoch = null,
      supported = false,
      readOnly = false,
      status = NativeSnapshotsStatus.unsupported,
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
  final List<double> binsDb;
  final List<double> bandEdgesHz;
  final String source;
  final String position;
  final int epoch;
  final DateTime receivedAt;

  AudioSpectrumFrame._({
    required this.ch,
    required List<double> binsDb,
    required List<double> bandEdgesHz,
    required this.source,
    required this.position,
    required this.epoch,
    required this.receivedAt,
  }) : binsDb = List.unmodifiable(binsDb),
       bandEdgesHz = List.unmodifiable(bandEdgesHz);

  static const maxBins = 1024;
  static const expiry = Duration(milliseconds: 1500);
  bool get isShared => ch == null || position == 'shared';
  bool get isFresh => DateTime.now().difference(receivedAt) < expiry;

  /// Provider human text supplies the source name; no selector mapping here.
  String get label {
    final name = source.replaceFirst(RegExp(r'\s*\(shared\)$'), '');
    return 'RTA, $name${isShared ? ', shared' : ''}';
  }

  static AudioSpectrumFrame? fromJson(Map<String, dynamic> e) {
    final bins = e['bins_db'], edges = e['band_edges_hz'];
    final channel = e['ch'], epoch = e['epoch'];
    final source = e['source'], position = e['position'];
    if (bins is! List ||
        bins.isEmpty ||
        bins.length > maxBins ||
        edges is! List ||
        edges.length != bins.length + 1 ||
        epoch is! int ||
        epoch < 0 ||
        (channel != null && (channel is! int || channel < 0)) ||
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
    return AudioSpectrumFrame._(
      ch: channel as int?,
      binsDb: [for (final v in bins) (v as num).toDouble()],
      bandEdgesHz: frequencies,
      source: source.trim(),
      position: position,
      epoch: epoch,
      receivedAt: DateTime.now(),
    );
  }
}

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

/// Cmd JSON strings the engine accepts (see `Cmd::known_tags` in
/// `crates/engine/src/protocol.rs`).

// ---------------------------------------------------------------------------
// Binary frames (SPEC 2a header + protocol.rs constants).
// ---------------------------------------------------------------------------
const int binTypeMeters = 1;
const int binTypeGr = 2;
const int binTypeTaps = 3;
const int binVersion = 1;
const int binHeaderLen = 12;

/// Decoded WS BINARY frame. `levels` for meters is linear 0..1; GR tap
/// levels are dB (24 dB full-scale); gate/comp are dB reduction.
class BinaryFrame {
  final String kind; // 'meters' | 'gr' | 'taps'
  final int seq;
  final int tMs;
  final int ch;
  final String tap;
  final List<double> levels;
  final double gate;
  final double comp;

  const BinaryFrame._({
    required this.kind,
    required this.seq,
    required this.tMs,
    this.ch = -1,
    this.tap = '',
    this.levels = const [],
    this.gate = double.nan,
    this.comp = double.nan,
  });

  factory BinaryFrame.meters(int seq, int tMs, List<double> levels) =>
      BinaryFrame._(kind: 'meters', seq: seq, tMs: tMs, levels: levels);
  factory BinaryFrame.gr(int seq, int tMs, int ch, double gate, double comp) =>
      BinaryFrame._(
        kind: 'gr',
        seq: seq,
        tMs: tMs,
        ch: ch,
        gate: gate,
        comp: comp,
      );
  factory BinaryFrame.taps(int seq, int tMs, String tap, List<double> levels) =>
      BinaryFrame._(kind: 'taps', seq: seq, tMs: tMs, tap: tap, levels: levels);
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
    if (n != 1 || bytes.length < binHeaderLen + 3) return null;
    return BinaryFrame.gr(
      seq,
      tMs,
      bytes[binHeaderLen],
      bytes[binHeaderLen + 1] / 4,
      bytes[binHeaderLen + 2] / 4,
    );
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
          : 'OpenFader server',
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
  final bool bypass;
  final String returnLabel;
  final Map<String, double> params;
  FxSlot({
    required this.slot,
    required this.type,
    this.on = true,
    this.level = double.nan,
    this.bypass = false,
    this.returnLabel = '',
    Map<String, double>? params,
  }) : params = params ?? {};
}

class OfflineChange {
  final int strip;
  final String id;
  final Object? from;
  final Object? to;
  const OfflineChange({
    required this.strip,
    required this.id,
    this.from,
    this.to,
  });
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

class EngineState {
  String clientId = '';
  String driver = 'sim';
  List<Strip> strips = [];
  List<GuardedProcessorTargets>? guardedProcessorTargets;
  List<double> meters = [];
  List<String> outputMeterTargets = const [];
  final _outputTelemetry = OutputMeterTelemetry();

  /// Scalar strip levels for one shell poll, in the current topology order.
  /// Resolve membership once and use the known flat-meter indices rather than
  /// scanning the topology and allocating a mono OutputMeterVm for every strip.
  List<double> stripMeterPeaks() {
    final targets = outputMeterTargets.toSet();
    final now = connected && targets.isNotEmpty ? DateTime.now() : null;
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
      if (i < meters.length && meters[i].isFinite) {
        peaks[i] = meters[i].clamp(0.0, 1.0);
      }
    }
    return peaks;
  }

  OutputMeterVm outputMeter(String target) {
    if (!connected) return const OutputMeterVm();
    if (outputMeterTargets.contains(target)) {
      final sample = _outputTelemetry.samples[target];
      return sample != null && sample.isFresh
          ? sample.meter
          : const OutputMeterVm();
    }
    // Existing flat topology meters remain the fallback for other providers.
    final index = strips.indexWhere((strip) => strip.key == target);
    if (index < 0 || index >= meters.length || !meters[index].isFinite) {
      return const OutputMeterVm();
    }
    return OutputMeterVm(levels: [meters[index].clamp(0.0, 1.0)]);
  }

  List<Map<String, dynamic>> topology = [];
  List<List<int>> stereoPairs = const [];
  Map<String, dynamic> routingCaps = {};
  List<Map<String, dynamic>> fxTypes = [];
  bool fxStateControls = false;
  String? clearSoloScope;
  String linkIp = '';
  String model = '';
  String firmware = '';
  int sampleRate = 0;
  int clientCount = 0;
  List<String> writers = [];

  // Extended R2 surface (all optional; absent until the engine sends them).
  double? mainFader;
  bool? mainMuted;
  Set<int> solos = {};
  Map<int, Map<String, Object>> params = {};
  Map<String, List<double>> taps = {}; // tap name -> levels
  Map<int, List<double>> spectrum = {}; // legacy demo magnitudes only
  AudioSpectrumFrame? audioSpectrum;
  int? _audioSpectrumEpoch;

  /// Clear presentation without forgetting the source epoch watermark.
  void clearAudioSpectrum() {
    audioSpectrum = null;
  }

  bool dynamicsMetersSupported = false;
  Set<int>? dynamicsMeterChannels;
  Map<int, Map<String, double>> dynamicsMeters = {};
  Map<int, double> grGate = {};
  Map<int, double> grComp = {};
  final Map<int, double> automixGain = {};
  final Map<int, DateTime> _automixGainAt = {};

  double? freshAutomixGain(int ch) {
    final at = _automixGainAt[ch];
    if (!connected ||
        at == null ||
        DateTime.now().difference(at).inMilliseconds >= 500) {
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

  String muteGroupLabel(int group) {
    final name = muteGroupNames[group]?.trim();
    return name == null || name.isEmpty ? '${group + 1}' : name;
  }

  Map<String, bool> subgroupAssign = {};
  Map<String, bool> muteGroupAssign = {};
  Map<int, String> locks = {};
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
  List<Map<String, dynamic>> factoryProcessorPresets = const [];
  List<DeviceEntry> devices = [];
  List<ServerEntry> servers = [];
  String? serverDiscoveryRequest;
  String? serverDiscoveryError;
  List<OfflineChange> offlineDiff = [];
  String linkState = '';
  String linkName = '';
  String error = '';
  String? errorLockedBy;
  int? errorCh;

  /// Latest explicitly correlated discovery/refresh completion. Parents match
  /// request_id; unrelated or old operations cannot complete their spinner.
  Map<String, dynamic>? deviceOperationComplete;
  ProviderDiagnostics? providerDiagnostics;
  final Map<String, Map<String, dynamic>> consoleControlNodes = {};
  final Map<String, Map<String, dynamic>> consoleControlResults = {};

  // Incremented when a desk session ends, including same-driver reconnects.
  int session = 0;
  int? _syncEpoch;
  int? get syncEpoch => _syncEpoch;
  int nativeProofRevision = 0;
  bool inputProcessorGuard = false;
  bool channelProcessingGuard = false;
  final Map<int, Set<String>> knownValues = {};

  bool valueKnown(int ch, String field) =>
      knownValues[ch]?.contains(field == 'muted' ? 'mute' : field) ?? false;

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
  List<OutputRelationship> outputRelationships = const [];
  bool outputRelationshipsValid = true;
  Set<String> meterTaps = {};
  int meterSeq = 0;

  bool get connected =>
      driver == 'sim' ? strips.isNotEmpty : linkState == 'connected';

  /// Discard values before a new connection, even to the same driver/IP.
  void resetSession() => _resetDesk();

  void _resetDesk() {
    session++;
    _nativeSnapshots = null;
    _nativeSnapshotsCaps = null;
    providerDiagnostics = null;
    consoleControlNodes.clear();
    consoleControlResults.clear();
    knownValues.clear();
    capsReady = false;
    inputProcessorGuard = false;
    guardedProcessorTargets = null;
    channelProcessingGuard = false;
    supportedParams.clear();
    parameterMetadata = {};
    factoryProcessorPresets = const [];
    destinationControls = const [];
    outputRelationships = const [];
    outputRelationshipsValid = true;
    factoryFxPresets = const [];
    fxResetTargets = const {};
    meterTaps.clear();
    strips = [];
    topology = [];
    stereoPairs = const [];
    routingCaps = {};
    fxTypes = [];
    fxStateControls = false;
    clearSoloScope = null;
    meters = [];
    outputMeterTargets = const [];
    _outputTelemetry.reset();
    params.clear();
    taps.clear();
    spectrum.clear();
    audioSpectrum = null;
    _audioSpectrumEpoch = null;
    dynamicsMetersSupported = false;
    dynamicsMeterChannels = null;
    dynamicsMeters.clear();
    grGate.clear();
    grComp.clear();
    automixGain.clear();
    _automixGainAt.clear();
    busFaders.clear();
    busMuted.clear();
    subgroupFaders.clear();
    subgroupMuted.clear();
    subgroupAssign.clear();
    muteGroupAssign.clear();
    muteGroups.clear();
    muteGroupNames.clear();
    busCount = 0;
    muteGroupCount = 0;
    subgroupCount = 0;
    solos.clear();
    locks.clear();
    fx = [];
    routing = [];
    mainFader = null;
    mainMuted = null;
    linkState = '';
    linkName = '';
    linkIp = '';
    model = '';
    firmware = '';
    error = '';
  }

  void _applyStripValues(int ch, Map<String, Object> values) {
    _noteKnown(ch, values.keys);
    params.putIfAbsent(ch, () => {}).addAll(values);
    final solo = values['solo'];
    if (solo is bool) {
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
      }
    }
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
        knownValues.clear();
        params.clear();
        consoleControlNodes.clear();
        destinationControls = const [];
        outputRelationships = const [];
        outputRelationshipsValid = true;
        factoryFxPresets = const [];
        fxResetTargets = const {};
        routing = [];
        fx = [];
        mainFader = null;
        mainMuted = null;
        busFaders.clear();
        busMuted.clear();
        subgroupFaders.clear();
        subgroupMuted.clear();
        subgroupAssign.clear();
        muteGroupAssign.clear();
        muteGroups.clear();
        muteGroupNames.clear();
        solos.clear();
        _outputTelemetry.reset();
        return true;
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
        return true;
      case 'you':
        clientId = (e['id'] as String?) ?? clientId;
        return false;
      case 'destination_controls':
        final epoch = e['epoch'];
        final rows = e['controls'];
        if (epoch is! int || epoch != _syncEpoch) return false;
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
        for (final row in rows) {
          if (row is! Map) return relationshipsChanged;
          final control = DestinationControlVm.fromJson(epoch, row);
          if (control == null ||
              controls.any(
                (c) => c.target == control.target && c.id == control.id,
              )) {
            return relationshipsChanged;
          }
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
        if (!relationshipsChanged &&
            !resetChanged &&
            controls.length == destinationControls.length &&
            Iterable.generate(controls.length)
                .every((i) => controls[i] == destinationControls[i])) {
          return false;
        }
        destinationControls = List.unmodifiable(controls);
        return true;
      case 'state':
        final nextDriver = e['driver'] as String? ?? driver;
        if (nextDriver != driver) _resetDesk();
        driver = nextDriver;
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
        if (raw.isNotEmpty || topology.isEmpty) {
          strips = [
            for (final row in raw)
              if (row is Map<String, dynamic>) Strip.fromJson(row),
          ];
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
            _applyStripValues(entry.key, entry.value);
          }
        }
        final mf = e['main_fader'];
        if (mf is num) mainFader = mf.toDouble().clamp(0.0, 1.0);
        return true;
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
        for (final field in fields.whereType<String>()) {
          knownValues[ch]?.remove(field);
          params[ch]?.remove(field);
        }
        return true;
      case 'diagnostics':
        if (e['epoch'] != _syncEpoch || e['driver'] != driver) return false;
        final diagnostics = ProviderDiagnostics.fromFrame(e);
        if (diagnostics == null) return false;
        providerDiagnostics = diagnostics;
        return true;
      case 'device_operation_complete':
        deviceOperationComplete = Map<String, dynamic>.unmodifiable(e);
        return true;
      case 'caps':
        final nextDriver = e['driver'] as String? ?? driver;
        if (nextDriver != driver) _resetDesk();
        driver = nextDriver;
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
        final nativeCaps = NativeSnapshotsVm.fromCaps(
          driver,
          e['native_snapshots'],
        );
        if (!nativeCaps.supported) _nativeSnapshots = null;
        _nativeSnapshotsCaps = nativeCaps;
        dynamicsMetersSupported = e['dynamics_meters'] == true;
        final dynamicsChannels = e['dynamics_meter_channels'];
        dynamicsMeterChannels = dynamicsChannels is List
            ? dynamicsChannels.whereType<int>().where((ch) => ch >= 0).toSet()
            : null;
        meterTaps = {
          for (final tap in e['meter_taps'] as List? ?? const [])
            if (tap is String) tap,
        };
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
        final types = e['fx'] is Map ? (e['fx'] as Map)['types'] : null;
        fxStateControls =
            e['fx'] is Map && (e['fx'] as Map)['state_controls'] == true;
        fxTypes = [
          for (final type in types is List ? types : const [])
            if (type is Map<String, dynamic>) type,
        ];
        final families = e['topology'];
        if (families is List) {
          final previous = {for (final strip in strips) strip.key: strip};
          topology = [
            for (final f in families)
              if (f is Map<String, dynamic>) f,
          ];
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
            _applyStripValues(entry.key, entry.value);
          }
        }
        // Absent means a legacy provider. A malformed advertised descriptor
        // denies every target, rather than falling back to legacy assumptions.
        if (!e.containsKey('guarded_processor_targets')) {
          guardedProcessorTargets = null;
        } else {
          final raw = e['guarded_processor_targets'];
          final known = strips.map((strip) => strip.key).toSet();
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
                  (v) => used.contains(v) || !strips.any((s) => s.ch == v),
                )) {
              validPairs = false;
              break;
            }
            used.addAll(pair.cast<int>());
            parsedPairs.add(List<int>.unmodifiable(pair.cast<int>()));
          }
        }
        stereoPairs = validPairs ? List.unmodifiable(parsedPairs) : const [];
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
        _outputTelemetry.apply(
          e,
          epoch: _syncEpoch,
          targets: outputMeterTargets,
        );
        return false;
      case 'meters':
        final raw = (e['levels'] as List?) ?? const [];
        if (!connected && raw.isNotEmpty) return false;
        meters = [for (final v in raw) ((v as num?) ?? 0.0).toDouble()];
        return false; // meter frames ride notifiers, never rebuild
      case 'audio_spectrum':
        final epoch = e['epoch'];
        if (epoch is! int ||
            epoch < 0 ||
            (_audioSpectrumEpoch != null && epoch < _audioSpectrumEpoch!)) {
          return false;
        }
        _audioSpectrumEpoch = epoch;
        audioSpectrum = AudioSpectrumFrame.fromJson(e);
        return false; // measured frames ride their own presentation notifier
      case 'spectrum':
        final ch = (e['ch'] as num?)?.toInt();
        final bins = e['bins'];
        if (ch == null || bins is! List) return false;
        spectrum[ch] = [for (final v in bins) ((v as num?) ?? 0.0).toDouble()];
        return false;
      case 'dynamics_meters':
        for (final ch in dynamicsMeters.keys) {
          grGate.remove(ch);
          grComp.remove(ch);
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
          final gateReduction = values['gate_reduction'];
          final compReduction = values['comp_reduction'];
          if (gateReduction != null) grGate[ch] = gateReduction;
          if (compReduction != null) grComp[ch] = compReduction;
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
          _automixGainAt[ch] = DateTime.now();
        } else {
          automixGain.remove(ch);
          _automixGainAt.remove(ch);
        }
        return false;
      case 'gr':
        final ch = (e['ch'] as num?)?.toInt();
        if (ch == null) return false;
        final g = e['gate'], c = e['comp'];
        if (g is num) grGate[ch] = g.toDouble();
        if (c is num) grComp[ch] = c.toDouble();
        return false;
      case 'taps':
        final tap = e['tap'] as String?;
        final raw = e['levels'];
        if (tap == null || raw is! List) return false;
        if (!connected && raw.isNotEmpty) return false;
        taps[tap] = [for (final v in raw) ((v as num?) ?? 0.0).toDouble()];
        return false;
      case 'bus':
        final b = (e['bus'] as num?)?.toInt();
        if (b == null) return false;
        final f = e['fader'], m = e['muted'];
        if (f is num) busFaders[b] = f.toDouble();
        if (m is bool) busMuted[b] = m;
        return true;
      case 'subgroup':
        final g = (e['group'] as num?)?.toInt();
        if (g == null) return false;
        final f = e['fader'], m = e['muted'];
        if (f is num) subgroupFaders[g] = f.toDouble();
        if (m is bool) subgroupMuted[g] = m;
        return true;
      case 'subgroup_assign':
        final ch = (e['ch'] as num?)?.toInt();
        final g = (e['group'] as num?)?.toInt();
        if (ch == null || g == null) return false;
        subgroupAssign['$ch:$g'] = (e['member'] as bool?) ?? false;
        return true;
      case 'mute_group':
        final g = (e['group'] as num?)?.toInt();
        if (g == null) return false;
        muteGroups[g] = (e['muted'] as bool?) ?? false;
        return true;
      case 'master':
        return applyMasterFrame(this, e);
      case 'mute_group_name':
        final g = (e['group'] as num?)?.toInt();
        final name = e['name'];
        if (g == null || g < 0 || g >= muteGroupCount || name is! String) {
          return false;
        }
        muteGroupNames[g] = name;
        return true;
      case 'mute_group_assign':
        final ch = (e['ch'] as num?)?.toInt();
        final g = (e['group'] as num?)?.toInt();
        if (ch == null || g == null) return false;
        muteGroupAssign['$ch:$g'] = (e['member'] as bool?) ?? false;
        return true;
      case 'main':
        final f = e['fader'], m = e['muted'];
        if (f is num) mainFader = f.toDouble();
        if (m is bool) mainMuted = m;
        return true;
      case 'solo':
        final ch = (e['ch'] as num?)?.toInt();
        if (ch == null) return false;
        _noteKnown(ch, ['solo']);
        if ((e['soloed'] as bool?) ?? false) {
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
        fx = [
          for (final s in raw)
            if (s is Map)
              FxSlot(
                slot: (s['slot'] as num?)?.toInt() ?? 0,
                type: (s['type'] as String?) ?? '',
                on: (s['on'] as bool?) ?? true,
                bypass: s['bypass'] as bool? ?? false,
                returnLabel: s['ret_label'] as String? ?? '',
                level: (s['level'] as num?)?.toDouble() ?? double.nan,
                params: s['params'] is Map
                    ? {
                        for (final kv in (s['params'] as Map).entries)
                          if (kv.key is String && kv.value is num)
                            kv.key as String: (kv.value as num).toDouble(),
                      }
                    : null,
              ),
        ];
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
        serverDiscoveryError = e['error'] as String?;
        return true;
      case 'devices':
        final raw = (e['list'] as List?) ?? const [];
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
        model = e['model'] as String? ?? model;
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
        if (linkState == 'connected' && e['state'] != 'connected') {
          // Invalidate pending edits/dialog targets as soon as control health
          // is lost, before an optional reconnect establishes its new epoch.
          session++;
        }
        linkIp = e['ip'] as String? ?? '';
        linkState = (e['state'] as String?) ?? linkState;
        if (linkState != 'connected') {
          _nativeSnapshots = null;
          _outputTelemetry.reset();
        }
        linkName = (e['name'] as String?) ?? linkName;
        return true;
      case 'locks':
        final holds = e['holds'];
        if (holds is! Map) return false;
        locks = {
          for (final kv in holds.entries)
            if (int.tryParse(kv.key.toString()) != null && kv.value is String)
              int.parse(kv.key.toString()): kv.value as String,
        };
        return true;
      case 'offline_diff':
        final raw = (e['changes'] as List?) ?? const [];
        offlineDiff = [
          for (final c in raw)
            if (c is Map)
              OfflineChange(
                strip: (c['strip'] as num?)?.toInt() ?? 0,
                id: (c['id'] as String?) ?? '',
                from: c['from'] as Object?,
                to: c['to'] as Object?,
              ),
        ];
        return true;
      case 'error':
        error = (e['message'] as String?) ?? error;
        errorLockedBy = e['locked_by'] as String?;
        errorCh = (e['ch'] as num?)?.toInt();
        return true;
      default:
        return false;
    }
  }

  /// Apply one decoded BINARY frame (meters/GR/taps). Never rebuilds.
  void applyBinary(BinaryFrame f) {
    if (!connected && (f.kind == 'gr' || f.levels.isNotEmpty)) return;
    meterSeq = f.seq;
    switch (f.kind) {
      case 'meters':
        meters = List.of(f.levels);
        break;
      case 'gr':
        if (f.ch >= 0) {
          grGate[f.ch] = f.gate;
          grComp[f.ch] = f.comp;
        }
        break;
      case 'taps':
        taps[f.tap] = List.of(f.levels);
        break;
    }
  }
}
