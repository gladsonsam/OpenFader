import 'dart:convert';
import 'dart:math' as math;

import 'package:material_ui/material_ui.dart';

import '../ui/console.dart';
import 'recorder.dart';

/// Owns the monitor config being edited and its coalescing save. The Monitor
/// tab and the Inputs grid share one instance so both edit the same config.
/// The recorder store owns state, commands and polling.
class RecorderMonitorController extends ChangeNotifier {
  RecorderMonitorController(this.store) {
    store.addListener(_syncFromStore);
    _adopt(_MonitorConfig.fromState(store.state));
    _dirty = _config.needsReview;
  }

  final RecorderStore store;
  late _MonitorConfig _config;
  bool _dirty = false;
  bool _saving = false;
  bool _saveAgain = false;
  bool _startAfterSave = false;
  bool _needsReview = false;
  bool _disposed = false;
  String? _actionError;

  @override
  void dispose() {
    _disposed = true;
    store.removeListener(_syncFromStore);
    super.dispose();
  }

  @override
  void notifyListeners() {
    if (!_disposed) super.notifyListeners();
  }

  void _adopt(_MonitorConfig config) {
    _config = config;
    _needsReview = config.needsReview;
  }

  void _syncFromStore() {
    if (_disposed) return;
    if (!_saving) {
      final next = _MonitorConfig.fromState(store.state);
      if (!_dirty) {
        _adopt(next);
        _dirty = next.needsReview;
      } else if (next.signature == _config.signature) {
        _dirty = false;
      }
    }
    notifyListeners();
  }

  void _edit(void Function(_MonitorConfig config) change) {
    change(_config);
    _dirty = true;
    _actionError = null;
    notifyListeners();
  }

  Map<String, dynamic> get _monitor => store.state['monitor'] is Map
      ? Map<String, dynamic>.from(store.state['monitor'] as Map)
      : const <String, dynamic>{};

  List<Map<String, dynamic>> get _outputs =>
      store.state['monitor_outputs'] is List
      ? (store.state['monitor_outputs'] as List)
            .whereType<Map>()
            .map((item) => Map<String, dynamic>.from(item))
            .toList()
      : const <Map<String, dynamic>>[];

  String? get _outputsError => store.state['monitor_outputs_error'] is String
      ? store.state['monitor_outputs_error'] as String
      : null;

  String? get _configError => store.state['monitor_config_error'] is String
      ? store.state['monitor_config_error'] as String
      : null;

  /// The first problem worth showing: a failed save, the host's control error
  /// or the monitor's own runtime error.
  String? get error {
    final control = store.state['control_error'];
    return _actionError ??
        (control is String ? control : null) ??
        _monitorError(_monitor);
  }

  /// Every notice for the Inputs tab, without duplicates.
  List<String> get notices => [
    ?error,
    if (_configError != null && _configError != error) _configError!,
  ];

  bool get needsReview => _needsReview;
  bool get dirty => _dirty;
  bool get saving => _saving;
  int get inputCount => _config.channels.length;
  int get monitoredCount =>
      _config.channels.where((channel) => channel.enabled).length;
  bool isMonitored(int index) => _config.channels[index].enabled;
  double gainDb(int index) => _config.channels[index].gainDb;
  double pan(int index) => _config.channels[index].pan;

  /// True while the monitor output is running.
  bool get active => _monitor['active'] == true;

  /// Why monitoring cannot exist on this host at all, or null.
  String? get unavailableReason =>
      _outputs.isEmpty && _outputsError != null && !active
      ? _outputsError
      : null;

  /// True when this host lists monitor outputs at all.
  bool get hostCanMonitor => _outputs.isNotEmpty;

  /// True when a monitor output is chosen.
  bool get hasOutput => _config.outputDeviceId.isNotEmpty;

  /// Why per-input monitor settings cannot be changed now, or null.
  String? get editReason {
    if (!store.connected) return 'Reconnect the recorder computer first.';
    if (_outputs.isEmpty) {
      return _outputsError ?? 'No monitor outputs are available on this host.';
    }
    if (_config.outputDeviceId.isEmpty) return 'Choose a monitor output first.';
    return null;
  }

  /// Sets monitoring for [indexes] without saving; call [apply] afterwards.
  void setMonitored(Iterable<int> indexes, bool value) => _edit((config) {
    for (final index in indexes) {
      if (index >= 0 && index < config.channels.length) {
        config.channels[index].enabled = value;
      }
    }
  });

  void setGainDb(int index, double value) =>
      _edit((config) => config.channels[index].gainDb = value);

  void setPan(int index, double value) =>
      _edit((config) => config.channels[index].pan = value);

  Future<void> apply({bool startAfter = false}) async {
    if (_disposed) return;
    if (_config.outputDeviceId.isEmpty) {
      _startAfterSave = false;
      notifyListeners();
      return;
    }
    _startAfterSave = _startAfterSave || startAfter;
    if (_saving) {
      _saveAgain = true;
      return;
    }
    _saving = true;
    _actionError = null;
    notifyListeners();
    var failed = false;
    do {
      _saveAgain = false;
      await store.command('configure_monitor', {'config': _config.toJson()});
      if (_disposed) return;
      final error = store.error;
      if (error != null) {
        failed = true;
        _actionError = error;
        break;
      }
    } while (_saveAgain);
    if (_disposed) return;
    _saving = false;
    if (failed) {
      _dirty = true;
      _startAfterSave = false;
    } else {
      _dirty = false;
      _needsReview = false;
      _config.needsReview = false;
    }
    notifyListeners();
    if (!failed && _startAfterSave) {
      _startAfterSave = false;
      await _start();
    }
  }

  Future<void> _start() async {
    await store.command('start_monitor');
    if (_disposed) return;
    _actionError = store.error;
    notifyListeners();
  }

  Future<void> stop() async {
    await store.command('stop_monitor');
    if (_disposed) return;
    _actionError = store.error;
    notifyListeners();
  }
}

/// Monitor output tab: output choice, start/stop and master gain. Per-input
/// settings live in the Inputs grid.
class RecorderMonitorPanel extends StatelessWidget {
  const RecorderMonitorPanel({super.key, required this.controller});

  final RecorderMonitorController controller;

  @override
  Widget build(BuildContext context) => ListenableBuilder(
    listenable: controller,
    builder: (context, _) {
      final store = controller.store;
      final state = store.state;
      final monitor = controller._monitor;
      final outputs = controller._outputs;
      final outputsError = controller._outputsError;
      final config = controller._config;
      final active = monitor['active'] == true;
      final busy =
          controller._saving ||
          store.pending ||
          state['monitor_pending'] == true ||
          !store.connected;
      final endpoint = outputs
          .where((item) => '${item['id']}' == config.outputDeviceId)
          .firstOrNull;
      final enabled = controller.monitoredCount;
      final ready = store.connected && enabled > 0 && endpoint != null;
      final startReason = !store.connected
          ? 'Reconnect the recorder computer to start monitoring.'
          : config.channels.isEmpty
          ? 'Choose an audio interface with inputs.'
          : outputs.isEmpty
          ? outputsError ?? 'No monitor outputs are available on this host.'
          : endpoint == null
          ? 'Choose a monitor output.'
          : enabled == 0
          ? 'Enable at least one input.'
          : null;
      if (outputs.isEmpty && outputsError != null && !active) {
        return ConsoleStatus(
          icon: Icons.headset_off,
          label: 'Monitor output unavailable',
          detail: outputsError,
          framed: false,
        );
      }
      return _buildOutput(
        context,
        monitor: monitor,
        outputs: outputs,
        outputsError: outputsError,
        config: config,
        endpoint: endpoint,
        active: active,
        enabled: enabled,
        busy: busy,
        ready: ready,
        startReason: startReason,
        notice: controller.error ?? controller._configError,
      );
    },
  );

  Widget _buildOutput(
    BuildContext context, {
    required Map<String, dynamic> monitor,
    required List<Map<String, dynamic>> outputs,
    required String? outputsError,
    required _MonitorConfig config,
    required Map<String, dynamic>? endpoint,
    required bool active,
    required int enabled,
    required bool busy,
    required bool ready,
    required String? startReason,
    required String? notice,
  }) {
    final detail = endpoint == null
        ? ''
        : ', ${endpoint['channels'] is num ? endpoint['channels'] : '?'} '
              'channels, ${endpoint['sample_rate'] is num ? endpoint['sample_rate'] : '?'} Hz';
    final showSave = controller._dirty && config.outputDeviceId.isNotEmpty;
    final save = ConsoleButton(
      label: controller._saving ? 'Saving' : 'Save settings',
      size: ConsoleButtonSize.dense,
      onPressed: busy ? null : controller.apply,
    );
    return Column(
      crossAxisAlignment: CrossAxisAlignment.stretch,
      children: [
        Row(
          spacing: AppDesign.spaceXs,
          children: [
            Expanded(
              child: ConsoleSelect<String>(
                label: 'Monitor output$detail',
                value: config.outputDeviceId,
                expand: true,
                maxWidth: double.infinity,
                options: [
                  const ('', 'Choose an output'),
                  for (final item in outputs)
                    ('${item['id']}', '${item['name']}'),
                ],
                onChanged: busy || outputs.isEmpty
                    ? null
                    : (id) {
                        controller._edit(
                          (config) => config.outputDeviceId = id,
                        );
                        controller.apply();
                      },
              ),
            ),
            ConsoleIconButton(
              label: active
                  ? 'Stop monitoring'
                  : startReason ?? 'Start monitoring',
              filled: true,
              selected: active,
              onPressed: busy
                  ? null
                  : active
                  ? controller.stop
                  : ready
                  ? () => controller.apply(startAfter: true)
                  : null,
              child: const Icon(Icons.power_settings_new),
            ),
            ConsoleIconButton(
              label: 'Mute output',
              filled: true,
              selected: config.muted,
              onPressed: busy
                  ? null
                  : () {
                      controller._edit(
                        (config) => config.muted = !config.muted,
                      );
                      controller.apply();
                    },
              child: Icon(config.muted ? Icons.volume_off : Icons.volume_up),
            ),
            ConsoleIconButton(
              label: 'Start automatically',
              filled: true,
              selected: config.autoStart,
              onPressed: busy
                  ? null
                  : () {
                      controller._edit(
                        (config) => config.autoStart = !config.autoStart,
                      );
                      controller.apply();
                    },
              child: const Icon(Icons.restart_alt),
            ),
            Builder(
              builder: (anchor) => ConsoleIconButton(
                label: 'Diagnostics',
                filled: true,
                onPressed: () => showAnchoredPopover<void>(
                  anchor,
                  (_) => _DiagnosticsPopover(store: controller.store),
                  width: 260,
                ),
                child: const Icon(Icons.info_outline),
              ),
            ),
          ],
        ),
        if (notice != null) ...[
          const SizedBox(height: AppDesign.spaceSm),
          Row(
            spacing: AppDesign.spaceSm,
            children: [
              Expanded(child: RecorderNotice(notice)),
              if (showSave) save,
            ],
          ),
        ] else if (showSave) ...[
          const SizedBox(height: AppDesign.spaceSm),
          Align(alignment: Alignment.centerLeft, child: save),
        ],
        const SizedBox(height: AppDesign.spaceMd),
        ConsolePanel(
          color: ConsolePalette.of(context).chip,
          child: MonitorDbSlider(
            label: 'Master gain',
            value: config.masterGainDb,
            enabled: !busy,
            onChanged: (value) =>
                controller._edit((config) => config.masterGainDb = value),
            onChangeEnd: (_) => controller.apply(),
          ),
        ),
        const SizedBox(height: AppDesign.spaceSm),
        ConsolePanel(
          color: ConsolePalette.of(context).chip,
          child: Column(
            crossAxisAlignment: CrossAxisAlignment.stretch,
            spacing: AppDesign.spaceXs,
            children: [
              _PeakMeter(
                label: 'L',
                peak: _number(monitor['peak_left']),
                muted: config.muted,
              ),
              _PeakMeter(
                label: 'R',
                peak: _number(monitor['peak_right']),
                muted: config.muted,
              ),
            ],
          ),
        ),
      ],
    );
  }
}

class _DiagnosticsPopover extends StatelessWidget {
  const _DiagnosticsPopover({required this.store});
  final RecorderStore store;

  @override
  Widget build(BuildContext context) => ListenableBuilder(
    listenable: store,
    builder: (context, _) {
      final monitor = store.state['monitor'] is Map
          ? store.state['monitor'] as Map
          : const <String, dynamic>{};
      return Padding(
        padding: AppDesign.panelPadding,
        child: Column(
          mainAxisSize: MainAxisSize.min,
          crossAxisAlignment: CrossAxisAlignment.stretch,
          children: [
            _DiagnosticRow(
              label: 'Dropped',
              value: _counter(monitor['dropped_frames']),
            ),
            _DiagnosticRow(
              label: 'Underrun',
              value: _counter(monitor['underrun_frames']),
            ),
            _DiagnosticRow(
              label: 'Clipped',
              value: _counter(monitor['clipped_frames']),
            ),
            _DiagnosticRow(
              label: 'Queued',
              value: _counter(monitor['queue_frames']),
            ),
            _DiagnosticRow(
              label: 'Clock drift',
              value: _drift(monitor['drift_ppm']),
            ),
          ],
        ),
      );
    },
  );
}

/// A problem the user should read, shown in body text with an icon rather
/// than in a warning colour.
class RecorderNotice extends StatelessWidget {
  const RecorderNotice(this.message, {super.key});
  final String message;

  @override
  Widget build(BuildContext context) => Semantics(
    liveRegion: true,
    child: Row(
      crossAxisAlignment: CrossAxisAlignment.start,
      spacing: AppDesign.spaceSm,
      children: [
        Icon(
          Icons.info_outline,
          size: AppDesign.sectionTitle,
          color: ConsolePalette.of(context).mutedText,
        ),
        Expanded(child: ConsoleText(message)),
      ],
    ),
  );
}

class MonitorDbSlider extends StatelessWidget {
  const MonitorDbSlider({
    super.key,
    required this.label,
    required this.value,
    required this.onChanged,
    this.onChangeEnd,
    this.enabled = true,
  });

  static const _min = -60.0;
  static const _max = 24.0;

  final String label;
  final double value;
  final bool enabled;
  final ValueChanged<double> onChanged;
  final ValueChanged<double>? onChangeEnd;

  @override
  Widget build(BuildContext context) {
    final clamped = value.clamp(_min, _max).toDouble();
    final text = '${clamped.toStringAsFixed(1)} dB';
    return ConsoleSlider(
      label: label,
      value: clamped,
      min: _min,
      max: _max,
      text: text,
      inline: true,
      fillFromStart: true,
      resetValue: 0,
      enabled: enabled,
      onChanged: onChanged,
      onChangeEnd: onChangeEnd,
      trailing: _SliderValue(text),
    );
  }
}

class MonitorPanSlider extends StatelessWidget {
  const MonitorPanSlider({
    super.key,
    required this.value,
    required this.onChanged,
    this.onChangeEnd,
    this.enabled = true,
  });

  final double value;
  final bool enabled;
  final ValueChanged<double> onChanged;
  final ValueChanged<double>? onChangeEnd;

  @override
  Widget build(BuildContext context) {
    final clamped = value.clamp(-1.0, 1.0).toDouble();
    final text = _panLabel(clamped);
    return ConsoleSlider(
      label: 'Pan',
      value: clamped,
      min: -1,
      max: 1,
      text: text,
      inline: true,
      pan: true,
      resetValue: 0,
      enabled: enabled,
      onChanged: onChanged,
      onChangeEnd: onChangeEnd,
      trailing: _SliderValue(text),
    );
  }
}

class _SliderValue extends StatelessWidget {
  const _SliderValue(this.text);
  final String text;

  @override
  Widget build(BuildContext context) => SizedBox(
    width: AppDesign.touchTarget + AppDesign.spaceLg,
    child: ConsoleText(
      text,
      role: ConsoleTextRole.caption,
      weight: FontWeight.w600,
      textAlign: TextAlign.right,
      maxLines: 1,
    ),
  );
}

class _PeakMeter extends StatelessWidget {
  const _PeakMeter({
    required this.label,
    required this.peak,
    required this.muted,
  });

  final String label;
  final double peak;
  final bool muted;

  @override
  Widget build(BuildContext context) {
    final p = ConsolePalette.of(context);
    final db = peak <= 0 ? -60.0 : 20 * math.log(peak) / math.ln10;
    final level = db.clamp(-60.0, 0.0).toDouble();
    final fraction = (level + 60) / 60;
    final color = muted || peak <= 0
        ? p.mutedText
        : peak >= 1
        ? p.mute
        : db >= -3
        ? p.amber
        : p.meter;
    return Row(
      children: [
        SizedBox(
          width: 18,
          child: ConsoleText(
            label,
            role: ConsoleTextRole.caption,
            tone: ConsoleTextTone.muted,
          ),
        ),
        Expanded(
          child: ClipRRect(
            borderRadius: BorderRadius.circular(2),
            child: Container(
              height: 10,
              color: p.well,
              alignment: Alignment.centerLeft,
              child: FractionallySizedBox(
                widthFactor: fraction.clamp(0.0, 1.0).toDouble(),
                heightFactor: 1,
                child: ColoredBox(color: color),
              ),
            ),
          ),
        ),
        SizedBox(
          width: 68,
          child: ConsoleText(
            muted
                ? 'Muted'
                : db <= -60
                ? '−∞ dB'
                : '${db.toStringAsFixed(1)} dB',
            role: ConsoleTextRole.caption,
            tone: ConsoleTextTone.muted,
            textAlign: TextAlign.right,
          ),
        ),
      ],
    );
  }
}

class _DiagnosticRow extends StatelessWidget {
  const _DiagnosticRow({required this.label, required this.value});

  final String label;
  final String value;

  @override
  Widget build(BuildContext context) => Padding(
    padding: const EdgeInsets.symmetric(vertical: 3),
    child: Row(
      children: [
        Expanded(
          child: ConsoleText(
            label,
            role: ConsoleTextRole.caption,
            tone: ConsoleTextTone.muted,
          ),
        ),
        ConsoleText(value, role: ConsoleTextRole.parameterValue),
      ],
    ),
  );
}

class _MonitorChannel {
  _MonitorChannel({
    required this.enabled,
    required this.gainDb,
    required this.pan,
  });

  factory _MonitorChannel.disabled() =>
      _MonitorChannel(enabled: false, gainDb: 0, pan: 0);

  bool enabled;
  double gainDb;
  double pan;

  Map<String, dynamic> toJson() => {
    'enabled': enabled,
    'gain_db': gainDb,
    'pan': pan,
  };
}

class _MonitorConfig {
  _MonitorConfig({
    required this.outputDeviceId,
    required this.autoStart,
    required this.channels,
    required this.masterGainDb,
    required this.muted,
    this.needsReview = false,
  });

  factory _MonitorConfig.fromState(Map state) {
    final monitor = state['monitor'] is Map
        ? state['monitor'] as Map
        : const <String, dynamic>{};
    final raw = monitor['config'] is Map
        ? monitor['config'] as Map
        : const <String, dynamic>{};
    final count = _inputChannelCount(state);
    final channels = <_MonitorChannel>[];
    final rawChannels = raw['channels'];
    if (rawChannels is List) {
      for (final entry in rawChannels.take(64)) {
        if (entry is Map) {
          channels.add(
            _MonitorChannel(
              enabled: entry['enabled'] == true,
              gainDb: _number(entry['gain_db']).clamp(-60.0, 24.0).toDouble(),
              pan: _number(entry['pan']).clamp(-1.0, 1.0).toDouble(),
            ),
          );
        } else {
          channels.add(_MonitorChannel.disabled());
        }
      }
    }
    final expected = count > 0 ? count : channels.length;
    final needsReview =
        count > 0 &&
        rawChannels is List &&
        rawChannels.isNotEmpty &&
        channels.length != count;
    while (channels.length < expected) {
      channels.add(_MonitorChannel.disabled());
    }
    if (channels.length > expected) {
      channels.removeRange(expected, channels.length);
    }
    return _MonitorConfig(
      outputDeviceId: raw['output_device_id'] is String
          ? raw['output_device_id'] as String
          : '',
      autoStart: raw['auto_start'] == true,
      channels: channels,
      masterGainDb: _number(raw['master_gain_db'])
          .clamp(-60.0, 24.0)
          .toDouble(),
      muted: raw['muted'] == true,
      needsReview: needsReview,
    );
  }

  String outputDeviceId;
  bool autoStart;
  List<_MonitorChannel> channels;
  double masterGainDb;
  bool muted;
  bool needsReview;

  Map<String, dynamic> toJson() => {
    'schema': 1,
    'output_device_id': outputDeviceId,
    'auto_start': autoStart,
    'channels': [for (final channel in channels) channel.toJson()],
    'master_gain_db': masterGainDb,
    'muted': muted,
  };

  String get signature => jsonEncode(toJson());
}

int _inputChannelCount(Map state) {
  final count = recorderChannelCount(state);
  if (count > 0) return count;
  return recorderChannelNames(state).length;
}

double _number(dynamic value) =>
    value is num && value.isFinite ? value.toDouble() : 0;

String? _monitorError(Map monitor) {
  final error = monitor['error'];
  return error is String && error.trim().isNotEmpty ? error : null;
}

String _counter(dynamic value) =>
    value is num && value >= 0 ? value.toInt().toString() : '—';

String _drift(dynamic value) => value is num && value.isFinite
    ? '${value.toDouble().toStringAsFixed(1)} ppm'
    : '—';

String _panLabel(double pan) => pan.abs() < .01
    ? 'C'
    : pan < 0
    ? 'L${(-pan * 100).round()}'
    : 'R${(pan * 100).round()}';
