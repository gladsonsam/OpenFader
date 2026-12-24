// Shell adapter: debug responsibility. The shell owns polling.
import 'dart:convert';

import '../engine.dart';
import '../core/file_dialog.dart';
import '../core/mixer_check.dart';
import '../core/provider_diagnostics.dart';
import '../screens/debug.dart';
import '../screens/recorder_monitor.dart' show recorderMonitorSupported;
import 'store_adapter.dart';

class ShellDebugStore extends ShellStoreAdapter implements DebugStore {
  ShellDebugStore(super.app, {required this.recorder});

  /// What the recorder says about itself, empty without one.
  final Map<String, dynamic> Function() recorder;

  DebugSection? get _monitor {
    final state = recorder();
    final monitor = state['monitor'];
    if (monitor is! Map || !recorderMonitorSupported(state)) return null;
    final drift = monitor['drift_ppm'];
    return DebugSection(title: 'monitor', lines: [
      'active=${monitor['active'] == true}',
      'lost=${monitor['dropped_frames'] ?? 0} missing=${monitor['underrun_frames'] ?? 0}',
      'clipped=${monitor['clipped_frames'] ?? 0} waiting=${monitor['queue_frames'] ?? 0}',
      'drift=${drift is num && drift.isFinite ? '${drift.toStringAsFixed(1)} ppm' : '—'}',
    ]);
  }

  int _tick = 0;

  @override
  int get tick => _tick;

  @override
  List<double> get spark => List.of(engine.meters);

  @override
  ProviderDiagnostics? get diagnostics => engine.providerDiagnostics;

  @override
  void requestDiagnostics(int offset) => send(Cmds.diagnostics(offset));

  @override
  bool get canCheckMixer => engine.functions?.contains('mixer_check') ?? false;

  @override
  MixerCheck? get mixerCheck => engine.mixerCheck;

  @override
  void checkMixer(bool run) {
    if (run) engine.mixerCheck = MixerCheck.starting;
    send(Cmds.mixerCheck(run: run));
    notifyListeners();
  }

  @override
  Future<bool> saveMixerCheck() async {
    final report = engine.mixerCheck?.report;
    if (report == null) return false;
    return saveFileAs(
      title: 'Save result',
      name: 'OpenFader mixer check.txt',
      mimeType: 'text/plain',
      bytes: utf8.encode(report),
    );
  }

  @override
  List<DebugSection> get sections => [
        DebugSection(title: 'link', lines: [
          'client=${engine.clientId}',
          'driver=${engine.driver}',
          'state=${engine.linkState} name=${engine.linkName}',
          'strips=${engine.strips.length} meters=${engine.meters.length}',
        ]),
        DebugSection(title: 'strips', lines: [
          for (final s in engine.strips.take(8))
            'ch${s.ch} ${s.key} "${s.name}" f=${s.fader.toStringAsFixed(3)} m=${s.muted}',
          if (engine.strips.length > 8) '… +${engine.strips.length - 8} more',
        ]),
        DebugSection(title: 'caps', lines: [
          'ready=${engine.capsReady} params=${engine.supportedParams.length}',
          ...engine.supportedParams.take(12),
        ]),
        DebugSection(title: 'live', lines: [
          'main_fader=${engine.mainFader} main_muted=${engine.mainMuted}',
          'solos=${engine.solos} locks=${engine.locks}',
          'scenes=${engine.scenes.length} fx=${engine.fx.length} routing=${engine.routing.length}',
          'gr=${engine.grGate.length}/${engine.grComp.length} spectrum=${engine.spectrum.length}',
        ]),
        ?_monitor,
        if (engine.error.isNotEmpty)
          DebugSection(title: 'error', lines: [engine.error]),
      ];

  @override
  Future<void> refresh() async {
    requestDiagnostics(0);
    captureFrame();
  }

  // Debug observes the shell drain because it must not own another poller.

  void captureFrame() {
    app.readMeters();
    _tick++;
    notifyListeners();
  }

  @override
  void sendHello() => send(Cmds.hello());

  @override
  void sendStats() => send(Cmds.stats());

  @override
  void scan() => send(Cmds.scan());

  @override
  void requestInfo() => send(Cmds.info());
}
