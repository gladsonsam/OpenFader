import 'dart:convert';
import 'dart:typed_data';

import 'core/destination_controls.dart';
import 'core/fx_presets.dart';
import 'core/fx_edit.dart';
import 'core/local_library.dart';
import 'core/output_relationships.dart';

class Cmds {
  static Map<String, Object> outputRelationship(OutputRelationship row) => {
    'id': row.id,
    'label': row.label,
    'members': row.members,
    'state': row.state.name,
    'canonical': row.canonical,
    'generation': row.generation,
    'revision': row.revision,
    if (row.unavailableReason != null)
      'unavailable_reason': row.unavailableReason!,
  };

  static String fxReset(String requestId, FxPresetTarget target) => jsonEncode({
    'cmd': 'fx_reset',
    'request_id': requestId,
    'epoch': target.epoch,
    'target': target.target,
    'guard': target.guard,
  });

  static String fxPreset(
    String requestId,
    FxPresetTarget target,
    FxPresetValues values,
  ) => jsonEncode({
    'cmd': 'fx_preset',
    'request_id': requestId,
    'epoch': target.epoch,
    'target': target.target,
    'values': values.toJson(),
    'guard': target.guard,
  });

  static String consoleControls(String requestId, String path) => jsonEncode({
    'cmd': 'console_controls',
    'request_id': requestId,
    'path': path,
  });
  static String consoleControlSet(
    String requestId,
    int epoch,
    String path,
    Object? value,
    Object revision,
  ) => jsonEncode({
    'cmd': 'console_control_set',
    'request_id': requestId,
    'epoch': epoch,
    'path': path,
    'value': value,
    'revision': revision,
  });

  // Direct edits have no reviewed plan of their own. Bind them before the
  // transport can enqueue them behind a mixer change. Reviewed commands
  // retain their original target and epoch.
  static const _liveEdits = {
    'fader', 'mute', 'main_fader', 'set_main_fader', 'main_mute',
    'solo', 'clear_solo', 'param', 'param_guarded',
    'bus_fader', 'bus_mute', 'subgroup_fader', 'subgroup_mute',
    'subgroup_assign', 'mute_group', 'mute_group_assign',
    'fx_set_type', 'fx_param', 'fx_on', 'fx_bypass',
  };

  static bool isLiveEdit(Object? name) => _liveEdits.contains(name);

  static String bindLiveEdit(String json, int? epoch,
      {Map<String, dynamic>? decoded}) {
    final command = decoded ?? jsonDecode(json) as Map<String, dynamic>;
    if (!isLiveEdit(command['cmd'])) return json;
    if (epoch == null ||
        command.containsKey('epoch') && command['epoch'] != epoch) {
      throw StateError('Mixer changed. Reopen the control.');
    }
    if (command.containsKey('epoch')) return json;
    return jsonEncode({...command, 'epoch': epoch});
  }

  static String connectSim() => '{"cmd":"connect","driver":"sim"}';
  static String connect([String driver = 'sim', String? addr]) => addr == null
      ? '{"cmd":"connect","driver":${_q(driver)}}'
      : '{"cmd":"connect","driver":${_q(driver)},"addr":${_q(addr)}}';
  static String scan() => '{"cmd":"scan"}';
  static String refreshDevices(String requestId, List<String> hosts) =>
      jsonEncode({
        'cmd': 'refresh_devices',
        'request_id': requestId,
        'hosts': hosts,
      });

  /// Local storage only; does not probe, connect, or disconnect a mixer.
  static String forgetSavedMixers(String requestId) {
    if (requestId.isEmpty) throw ArgumentError.value(requestId, 'requestId');
    return jsonEncode({'cmd': 'forget_saved_mixers', 'request_id': requestId});
  }

  static String discoverDevices(String requestId) =>
      jsonEncode({'cmd': 'discover_devices', 'request_id': requestId});
  static String probe(String addr) => '{"cmd":"probe","addr":${_q(addr)}}';

  static String connectDevice(String id) =>
      '{"cmd":"connect_device","id":${_q(id)}}';
  static String disconnect() => '{"cmd":"disconnect"}';
  static String info() => '{"cmd":"info"}';
  static String stats() => '{"cmd":"stats"}';
  static String diagnostics([int offset = 0]) =>
      jsonEncode({'cmd': 'diagnostics', 'offset': offset});
  static String mixerCheck({required bool run}) =>
      jsonEncode({'cmd': 'mixer_check', 'run': run});

  /// The app applies [destinationChanges]. A tool that only keeps the last
  /// message of each type leaves them out.
  static String hello([
    bool binaryMeters = true,
    bool? taps,
    bool? destinationChanges,
    bool? binaryOutputs,
    bool? joinedParams,
  ]) => jsonEncode({
    'cmd': 'hello',
    'binary_meters': binaryMeters,
    'meter_batches': true,
    'strip_params': true,
    'output_levels': true,
    'taps': ?taps,
    'destination_changes': ?destinationChanges,
    'binary_outputs': ?binaryOutputs,
    'joined_params': ?joinedParams,
  });

  /// Whether nobody looks at this device now. The host sends it no meters
  /// then. Everything else still arrives.
  static String quiet(bool on) => '{"cmd":"hello","quiet":$on}';

  /// Whether this device shows an analyzer now. The host sends it no spectrum
  /// otherwise.
  static String spectrum(bool on) => '{"cmd":"hello","spectrum":$on}';

  /// Ask for all outputs again. The host sends only changes otherwise.
  static String wholeDestinations() =>
      '{"cmd":"hello","destination_changes":true}';
  static String fader(
    int ch,
    double value, [
    String? key,
    OutputRelationship? relationship,
  ]) => jsonEncode({
    'cmd': 'fader',
    'ch': ch,
    'value': value,
    'key': ?key,
    if (relationship != null)
      'output_relationship': outputRelationship(relationship),
  });
  static String mute(
    int ch,
    bool muted, [
    String? key,
    OutputRelationship? relationship,
  ]) => jsonEncode({
    'cmd': 'mute',
    'ch': ch,
    'muted': muted,
    'key': ?key,
    if (relationship != null)
      'output_relationship': outputRelationship(relationship),
  });
  static String mainFader(double value) =>
      '{"cmd":"main_fader","value":$value}';
  static String mainMute(bool muted) => '{"cmd":"main_mute","muted":$muted}';
  static String solo(int ch, bool soloed) =>
      '{"cmd":"solo","ch":$ch,"soloed":$soloed}';
  static String clearSolo() => '{"cmd":"clear_solo"}';
  static String param(
    int ch,
    String field,
    Object value, {
    OutputRelationship? relationship,
  }) => jsonEncode({
    'cmd': 'param',
    'ch': ch,
    'field': field,
    'value': value,
    if (relationship != null)
      'output_relationship': outputRelationship(relationship),
  });
  static String destinationParam(
    String requestId,
    DestinationControlVm target,
    double value, {
    List<DestinationControlVm>? guard,
    OutputRelationship? relationship,
  }) => jsonEncode({
    'cmd': 'destination_param',
    if (relationship != null)
      'output_relationship': outputRelationship(relationship),
    if (guard != null) 'guard': guard.map((c) => c.descriptor).toList(),
    'request_id': requestId,
    'target': target.target,
    'control': target.id,
    'epoch': target.epoch,
    'expected':
        target.wireValue(target.value ?? double.nan) ??
        (throw ArgumentError.value(
          target.value,
          'expected',
          'Destination value is outside its wire domain',
        )),
    'value':
        target.wireValue(value) ??
        (throw ArgumentError.value(
          value,
          'value',
          'Destination value is outside its wire domain',
        )),
  });
  static String paramGuarded(
    int ch,
    String field,
    Object value,
    Map<String, Object> expect, {
    OutputRelationship? relationship,
  }) => jsonEncode({
    'cmd': 'param_guarded',
    if (relationship != null)
      'output_relationship': outputRelationship(relationship),
    'ch': ch,
    'field': field,
    'value': value,
    'expect': expect,
  });
  static String spectrumTarget(int? ch,
          {int? requestId,
          int? epoch,
          int? spectrumEpoch,
          String? position,
          bool resume = false,
          bool soloPriority = false}) =>
      jsonEncode({
        'cmd': 'spectrum_target',
        'ch': ch,
        'request_id': ?requestId,
        'epoch': ?epoch,
        'spectrum_epoch': ?spectrumEpoch,
        'position': ?position,
        if (resume) 'resume': true,
        if (soloPriority) 'solo_priority': true,
      });
  /// The open channel, and in [fx] the open effect from 1, or 0 for none.
  /// Without [fx] the host keeps what it knows about the effect.
  static String focus(List<int> chs, {int? fx}) => jsonEncode({
    'cmd': 'focus',
    if (chs.length == 1) 'ch': chs.first else 'chs': chs,
    'fx': ?fx,
  });
  static String selectStrip(String key) =>
      '{"cmd":"select_strip","key":${_q(key)}}';
  static String shown(List<int> chs) =>
      jsonEncode({'cmd': 'shown', 'chs': chs});
  static String readFirst(List<String> fields) =>
      jsonEncode({'cmd': 'read_first', 'fields': fields});
  static String lock(int ch) => '{"cmd":"lock","ch":$ch}';
  static String unlock(int ch) => '{"cmd":"unlock","ch":$ch}';
  static String listShows() => '{"cmd":"list_shows"}';
  static String localLibraryStatus() => '{"cmd":"local_library_status"}';
  static String localLibraryDocument(String requestId) =>
      jsonEncode({'cmd': 'local_library_document', 'request_id': requestId});
  static String localLibraryRecall(
          String requestId, String driver, int epoch, LocalRecallTarget target,
          {int? fadeMs}) =>
      jsonEncode({
        'cmd': 'local_library_recall',
        'request_id': requestId,
        'driver': driver,
        'epoch': epoch,
        'scene': target.toJson(),
        'fade_ms': ?fadeMs,
      });
  static String localLibraryMutate(
    String requestId,
    int expectedRevision,
    LocalLibraryAction action,
  ) {
    if (requestId.isEmpty || expectedRevision < 0) {
      throw ArgumentError('A request id and current revision are required');
    }
    return jsonEncode({
      'cmd': 'local_library_mutate',
      'request_id': requestId,
      'expected_revision': expectedRevision,
      'action': action.toJson(),
    });
  }

  static String captureScene(String show, String name) =>
      '{"cmd":"capture_scene","show":${_q(show)},"name":${_q(name)}}';
  static String recallScene(String show, String name, [int? fadeMs]) =>
      '{"cmd":"recall_scene","show":${_q(show)},"name":${_q(name)},"fade_ms":${fadeMs ?? 'null'}}';

  static String sceneRecall(int n, [int? fadeMs]) =>
      '{"cmd":"scene_recall","n":$n${fadeMs == null ? '' : ',"fade_ms":$fadeMs'}}';

  static String fxSetType(int slot, String type) =>
      '{"cmd":"fx_set_type","slot":$slot,"type":${_q(type)}}';
  static String fxSetTypeGuarded(String requestId, FxAlgorithm before,
          String next, Object guard, Map<String, double> expected) =>
      jsonEncode({
        'cmd': 'fx_set_type_guarded',
        'request_id': requestId,
        'slot': before.slot,
        'algorithm': before.name,
        'next': next,
        'guard': guard,
        'expected': expected,
      });
  static String fxParam(int slot, String id, double value) =>
      '{"cmd":"fx_param","slot":$slot,"id":${_q(id)},"value":$value}';
  static String fxParamGuarded(String requestId, FxParameter param, double value,
          {FxPair? paired}) =>
      jsonEncode({
        'cmd': 'fx_param_guarded',
        'request_id': requestId,
        'driver': param.algorithm.driver,
        'epoch': param.algorithm.epoch,
        'generation': param.algorithm.generation,
        'revision': param.algorithm.revision,
        'slot': param.algorithm.slot,
        'algorithm': param.algorithm.name,
        'id': param.id,
        'param_revision': param.revision,
        'expected': param.value,
        'value': value,
        if (paired != null) 'paired': fxPairGuard(paired),
      });
  static String fxBypass(int slot, bool bypass) =>
      '{"cmd":"fx_bypass","slot":$slot,"bypass":$bypass}';
  static String fxOn(int slot, bool on) =>
      '{"cmd":"fx_on","slot":$slot,"on":$on}';

  /// Opens a model without a mixer. [fresh] forgets what was prepared so far.
  static String offline(String driver, String model, {bool fresh = false}) =>
      jsonEncode({
        'cmd': 'offline',
        'driver': driver,
        'model': model,
        if (fresh) 'fresh': true,
      });
  static String prepare(String requestId, Map<String, dynamic> action) =>
      jsonEncode({
        'cmd': 'prepare',
        'request_id': requestId,
        'action': action,
      });

  static String busFader(
    int bus,
    double value, {
    OutputRelationship? relationship,
  }) => jsonEncode({
    'cmd': 'bus_fader',
    'bus': bus,
    'value': value,
    if (relationship != null)
      'output_relationship': outputRelationship(relationship),
  });
  static String busMute(
    int bus,
    bool muted, {
    OutputRelationship? relationship,
  }) => jsonEncode({
    'cmd': 'bus_mute',
    'bus': bus,
    'muted': muted,
    if (relationship != null)
      'output_relationship': outputRelationship(relationship),
  });
  static String subgroupFader(
    int group,
    double value, {
    OutputRelationship? relationship,
  }) => jsonEncode({
    'cmd': 'subgroup_fader',
    'group': group,
    'value': value,
    if (relationship != null)
      'output_relationship': outputRelationship(relationship),
  });
  static String subgroupMute(
    int group,
    bool muted, {
    OutputRelationship? relationship,
  }) => jsonEncode({
    'cmd': 'subgroup_mute',
    'group': group,
    'muted': muted,
    if (relationship != null)
      'output_relationship': outputRelationship(relationship),
  });
  static String subgroupAssign(
    int ch,
    int group,
    bool member, {
    OutputRelationship? relationship,
  }) => jsonEncode({
    'cmd': 'subgroup_assign',
    'ch': ch,
    'group': group,
    'member': member,
    if (relationship != null)
      'output_relationship': outputRelationship(relationship),
  });
  static String muteGroup(int group, bool muted) =>
      '{"cmd":"mute_group","group":$group,"muted":$muted}';
  static String muteGroupAssign(int ch, int group, bool member) =>
      '{"cmd":"mute_group_assign","ch":$ch,"group":$group,"member":$member}';

  static String _q(String s) =>
      '"${s.replaceAll('\\', '\\\\').replaceAll('"', '\\"')}"';
}

// ---------------------------------------------------------------------------
// EngineApi: transport behind the UI. `FfiEngine` drives the real embedded
// engine; the sim engine drives the same Cmd/Event JSON in memory.
// ---------------------------------------------------------------------------
abstract class EngineApi {
  Future<String> boot();
  Future<void> cmd(String clientId, String json);

  /// Ordered JSON strings, optionally interleaved with decoded BinaryFrame
  /// telemetry on WebSocket transports. Keep session changes in wire order.
  Future<List<Object>> poll(String clientId, int cap);

  // Hot meter path: length-prefixed binary frames; non-meter events stay
  // on [poll] (JSON fallback, never lost).
  Future<Uint8List> pollBinary(String clientId, int cap);
  Future<void> resync(String clientId);
}

/// Shows a mixer from memory. Commands go nowhere, and the mixer counts as
/// not connected.
abstract interface class LastKnownEngine implements EngineApi {}

/// An automatically reconnecting transport may replace its underlying
/// actor without replacing the EngineApi. Only the consumer of that actor's
/// ordered snapshot and hello can enable commands on its connection.
abstract interface class SessionEngineApi implements EngineApi {
  int get polledSession;
  void confirmSession(int session);
}

/// Public sign-in label for matching an authorized client with the owner's
/// client list. No credential crosses this boundary.
abstract interface class RemoteClientEngine implements SessionEngineApi {
  String get publicSessionCode;
}

/// Explicit opt-in for commands carrying the contents of local documents.
/// Browser and remote transports must never forward those contents.
abstract interface class LocalSceneFileEngine implements EngineApi {}

/// Device-local control surface only. Neither command transport nor the
/// remote host receives port names, controller addresses or MIDI frames.
abstract interface class LocalMidiEngine implements EngineApi {
  bool get midiSupported;
  Object? get midiOwner;
  Future<String> surfaceMidi(String request);
}
