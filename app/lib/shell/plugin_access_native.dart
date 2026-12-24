import 'dart:async' show unawaited;
import 'dart:io' show Platform;

import 'package:flutter/foundation.dart' show ValueListenable;
import 'package:flutter/widgets.dart';

import '../boot/host_transport.dart';
import '../core/plugin_access.dart';
import '../core/plugin_rack.dart';
import '../screens/plugins.dart';
import '../screens/plugins_chain.dart';
import '../screens/live_insert.dart' show LiveInsertBar, LiveInsertKey;
import '../screens/plugins_parts.dart' show changePlugins;
import '../screens/recorder.dart'
    show RecorderStore, recorderChannelCount, recorderChannelNames;
import 'plugin_store.dart';
import 'stop_over_dialogs.dart' show StopKeyPlace;

/// The compiler knows the answer for the system it builds for, so phone and
/// tablet builds drop the branch below and all that only it uses.
@pragma('vm:platform-const')
bool get _computer =>
    Platform.isLinux || Platform.isMacOS || Platform.isWindows;

/// Null where plugins have no place. The host keeps them to its own computer,
/// so an app that is connected to another one has none.
PluginAccess? startPlugins(HostTransport? host, RecorderStore recorder) {
  if (_computer) {
    if (host != null && host.supportsAdministration) {
      return _Plugins(ShellPluginStore(host, recorder));
    }
  }
  return null;
}

class _Plugins implements PluginAccess {
  _Plugins(this._store);
  final ShellPluginStore _store;

  @override
  ValueListenable<PluginOverview> get overview => _store.overview;

  @override
  void tick() => _store.tick();
  @override
  void closeWindows() => unawaited(_store.closeWindows());
  @override
  void dispose() => _store.dispose();

  @override
  Widget view(
    PluginTarget target, {
    required PluginPlace place,
    required VoidCallback onClose,
  }) => PluginsView(
    store: _store,
    target: target,
    place: place,
    onClose: onClose,
  );

  @override
  Future<void> undo(BuildContext context) async {
    if (_store.rack.undo != null) await changePlugins(context, _store.undo);
  }

  @override
  Future<void> redo(BuildContext context) async {
    if (_store.rack.redo != null) await changePlugins(context, _store.redo);
  }

  @override
  ValueListenable<bool> get live => _store.inserts.live;
  @override
  ValueListenable<bool> get ended => _store.inserts.ended;
  @override
  Future<bool> stop(BuildContext context) =>
      changePlugins(context, _store.inserts.allOff);
  @override
  Widget stopKey() =>
      StopKeyPlace(child: LiveInsertKey(inserts: _store.inserts));
  @override
  Widget stopBar() => LiveInsertBar(inserts: _store.inserts, action: stopKey());

  @override
  int? trackOf(Map recorder, List<Map> takes, int strip) {
    // Nothing to put on a channel before some were found.
    if (!overview.value.available || !overview.value.found) return null;
    final strips = recorder['capture_strip_ids'];
    if (strips is! List) return null;
    final lane = strips.indexWhere(
      (carried) => carried is List && carried.contains(strip),
    );
    if (lane < 0) return null;
    switch (recorder['input_mode'] ?? 'live') {
      case 'live':
        return lane;
      case 'soundcheck':
        // The take may hold its tracks in another order than the interface.
        final sources = recorder['capture_sources'];
        final take = _loaded(recorder, takes);
        if (take == null || sources is! List || lane >= sources.length) {
          return null;
        }
        final source = sources[lane];
        final recorded =
            _of(take, 'playback_sources') ?? _of(take, 'capture_sources');
        if (source is! String || source.isEmpty || recorded is! List) {
          return null;
        }
        final track = recorded.indexOf(source);
        return track >= 0 && recorded.lastIndexOf(source) == track
            ? track
            : null;
      default:
        return null;
    }
  }

  @override
  Future<void> openTrack(
    BuildContext context,
    Map recorder,
    List<Map> takes,
    int track,
  ) async {
    final take = recorder['input_mode'] == 'soundcheck'
        ? _loaded(recorder, takes)
        : null;
    final id = take?['id'];
    final strips = recorder['capture_strip_ids'];
    final captured = recorder['capture_channel_names'];
    final name = take == null ? null : _of(take, 'name');
    await showPluginChain(
      context,
      _store,
      PluginTarget(
        scope: id is String
            ? PluginScope.recording(id)
            : const PluginScope.inputs(),
        title: id is! String
            ? 'Inputs'
            : name is String && name.trim().isNotEmpty
            ? name
            : 'Take ${takes.indexOf(take!) + 1}',
        // The inputs have one entry each there, even before a recording.
        channels: take == null && strips is List
            ? strips.length
            : recorderChannelCount(take),
        names: recorderChannelNames(
          take ??
              {
                'channel_names': captured is List && captured.isNotEmpty
                    ? captured
                    : recorder['channel_names'],
              },
        ),
      ),
      track,
    );
  }

  static Map? _loaded(Map recorder, List<Map> takes) => takes
      .where((take) => take['id'] == recorder['selected_take_id'])
      .firstOrNull;

  /// A field of a take, which some hosts keep in its manifest.
  static Object? _of(Map take, String field) {
    final manifest = take['manifest'];
    return take[field] ?? (manifest is Map ? manifest[field] : null);
  }
}
