import 'dart:convert';
import 'dart:math' as math;

import 'package:material_ui/material_ui.dart';

import '../ui/console.dart';
import 'recorder.dart';

/// Opens the input-monitor panel from the recorder toolbar.
Future<void> showRecorderMonitor(BuildContext context, RecorderStore store) =>
    showModalBottomSheet<void>(
      context: context,
      isScrollControlled: true,
      useSafeArea: true,
      constraints: const BoxConstraints(maxWidth: 720),
      builder: (sheetContext) => SizedBox(
        height: MediaQuery.sizeOf(sheetContext).height * .85,
        child: SingleChildScrollView(
          padding: const EdgeInsets.all(AppDesign.spaceLg),
          child: RecorderMonitorPanel(
            store: store,
            onClose: () => Navigator.pop(sheetContext),
          ),
        ),
      ),
    );

/// Routes interface inputs to an OS output endpoint. The recorder store owns
/// state, commands and polling; this panel only edits the monitor config.
class RecorderMonitorPanel extends StatefulWidget {
  const RecorderMonitorPanel({super.key, required this.store, this.onClose});

  final RecorderStore store;

  /// Shown as a close action when the panel is presented on its own.
  final VoidCallback? onClose;

  @override
  State<RecorderMonitorPanel> createState() => _RecorderMonitorPanelState();
}

class _RecorderMonitorPanelState extends State<RecorderMonitorPanel> {
  _MonitorConfig? _config;
  bool _dirty = false;
  bool _saving = false;
  bool _saveAgain = false;
  bool _startAfterSave = false;
  bool _showDiagnostics = false;
  bool _needsReview = false;
  String? _actionError;

  @override
  void initState() {
    super.initState();
    widget.store.addListener(_syncFromStore);
    _adopt(_MonitorConfig.fromState(widget.store.state));
    _dirty = _config!.needsReview;
  }

  @override
  void didUpdateWidget(covariant RecorderMonitorPanel oldWidget) {
    super.didUpdateWidget(oldWidget);
    if (oldWidget.store != widget.store) {
      oldWidget.store.removeListener(_syncFromStore);
      widget.store.addListener(_syncFromStore);
      _adopt(_MonitorConfig.fromState(widget.store.state));
      _dirty = _config!.needsReview;
    }
  }

  @override
  void dispose() {
    widget.store.removeListener(_syncFromStore);
    super.dispose();
  }

  void _adopt(_MonitorConfig config) {
    _config = config;
    _needsReview = config.needsReview;
  }

  void _syncFromStore() {
    if (!mounted) return;
    if (_saving) {
      setState(() {});
      return;
    }
    final next = _MonitorConfig.fromState(widget.store.state);
    setState(() {
      if (!_dirty) {
        _adopt(next);
        _dirty = next.needsReview;
      } else if (next.signature == _config?.signature) {
        _dirty = false;
      }
    });
  }

  void _edit(void Function(_MonitorConfig config) change) {
    final config = _config;
    if (config == null) return;
    setState(() {
      change(config);
      _dirty = true;
      _actionError = null;
    });
  }

  Future<void> _apply({bool startAfter = false}) async {
    final config = _config;
    if (config == null) return;
    if (config.outputDeviceId.isEmpty) {
      setState(() => _startAfterSave = false);
      return;
    }
    _startAfterSave = _startAfterSave || startAfter;
    if (_saving) {
      _saveAgain = true;
      return;
    }
    setState(() {
      _saving = true;
      _actionError = null;
    });
    var failed = false;
    do {
      _saveAgain = false;
      await widget.store.command('configure_monitor', {
        'config': _config!.toJson(),
      });
      if (!mounted) return;
      final error = widget.store.error;
      if (error != null) {
        failed = true;
        _actionError = error;
        break;
      }
    } while (_saveAgain);
    if (!mounted) return;
    setState(() {
      _saving = false;
      if (failed) {
        _dirty = true;
        _startAfterSave = false;
      } else {
        _dirty = false;
        _needsReview = false;
        _config?.needsReview = false;
      }
    });
    if (!failed && mounted && _startAfterSave) {
      _startAfterSave = false;
      await _start();
    }
  }

  Future<void> _start() async {
    await widget.store.command('start_monitor');
    if (!mounted) return;
    setState(() => _actionError = widget.store.error);
  }

  Future<void> _stop() async {
    await widget.store.command('stop_monitor');
    if (!mounted) return;
    setState(() => _actionError = widget.store.error);
  }

  @override
  Widget build(BuildContext context) {
    final p = ConsolePalette.of(context);
    final store = widget.store;
    final state = store.state;
    final monitor = state['monitor'] is Map
        ? Map<String, dynamic>.from(state['monitor'] as Map)
        : const <String, dynamic>{};
    final outputs = state['monitor_outputs'] is List
        ? (state['monitor_outputs'] as List)
              .whereType<Map>()
              .map((item) => Map<String, dynamic>.from(item))
              .toList()
        : const <Map<String, dynamic>>[];
    final outputsError = state['monitor_outputs_error'] is String
        ? state['monitor_outputs_error'] as String
        : null;
    final configError = state['monitor_config_error'] is String
        ? state['monitor_config_error'] as String
        : null;
    final names = recorderChannelNames(state);
    final config = _config!;
    final active = monitor['active'] == true;
    final controlError = state['control_error'] is String
        ? state['control_error'] as String
        : null;
    final error = _actionError ?? controlError ?? _monitorError(monitor);
    final busy =
        _saving ||
        store.pending ||
        state['monitor_pending'] == true ||
        !store.connected;
    final endpoint = outputs
        .where((item) => '${item['id']}' == config.outputDeviceId)
        .firstOrNull;
    final enabled = config.channels.where((channel) => channel.enabled).length;
    final ready = store.connected && enabled > 0 && endpoint != null;
    final startReason = !store.connected
        ? 'Reconnect the recorder computer to start monitoring.'
        : config.channels.isEmpty
        ? 'Choose an audio interface with inputs in Audio setup.'
        : outputs.isEmpty
        ? outputsError ?? 'No monitor outputs are available on this host.'
        : endpoint == null
        ? 'Choose a monitor output.'
        : enabled == 0
        ? 'Enable at least one input.'
        : null;
    final pairs = [
      for (var start = 0; start + 1 < config.channels.length; start += 2)
        (start, '${start + 1}–${start + 2}', start ~/ 2),
    ];
    final selectedPair = pairs
        .where(
          (pair) =>
              config.channels[pair.$1].enabled &&
              config.channels[pair.$1 + 1].enabled &&
              config.channels.where((channel) => channel.enabled).length == 2,
        )
        .firstOrNull
        ?.$3;

    return Column(
      crossAxisAlignment: CrossAxisAlignment.stretch,
      children: [
        Row(
          children: [
            const Expanded(
              child: ConsoleText(
                'Input monitoring',
                role: ConsoleTextRole.sectionTitle,
              ),
            ),
            if (widget.onClose case final close?)
              ConsoleIconButton(
                label: 'Close input monitoring',
                onPressed: close,
                child: const Icon(Icons.close),
              ),
          ],
        ),
        const SizedBox(height: AppDesign.spaceSm),
        ConsoleText(
          controlError != null
              ? 'Monitor status is unavailable. Audio may still be running.'
              : active
              ? enabled == 0
                    ? 'Monitoring is active with no inputs enabled.'
                    : 'Monitoring $enabled ${enabled == 1 ? 'input' : 'inputs'}'
                          '${endpoint == null ? '' : ' through ${endpoint['name']}'}.'
              : 'Input monitoring is off. It uses the recorder computer’s audio '
                    'interface and does not depend on a network mixer.',
          tone: controlError != null
              ? ConsoleTextTone.warning
              : active
              ? ConsoleTextTone.success
              : ConsoleTextTone.muted,
        ),
        if (error != null) ...[
          const SizedBox(height: AppDesign.spaceXs),
          ConsoleText(error, tone: ConsoleTextTone.warning),
        ],
        if (configError != null) ...[
          const SizedBox(height: AppDesign.spaceXs),
          ConsoleText(configError, tone: ConsoleTextTone.warning),
        ],
        const SizedBox(height: AppDesign.spaceMd),
        ConsolePanel(
          child: Column(
            crossAxisAlignment: CrossAxisAlignment.stretch,
            children: [
              const ConsoleText(
                'Monitor output',
                role: ConsoleTextRole.rowLabel,
                weight: FontWeight.w600,
              ),
              const SizedBox(height: AppDesign.spaceXs),
              ConsoleText(
                outputs.isEmpty
                    ? outputsError ?? 'Monitor outputs appear after the host scans the audio interfaces.'
                    : 'Inputs are mixed to this endpoint at its own sample rate.',
                role: ConsoleTextRole.caption,
                tone: outputsError != null && outputs.isEmpty
                    ? ConsoleTextTone.warning
                    : ConsoleTextTone.muted,
              ),
              const SizedBox(height: AppDesign.spaceSm),
              Align(
                alignment: Alignment.centerLeft,
                child: ConsoleSelect<String>(
                  label: 'Monitor output',
                  value: config.outputDeviceId,
                  options: [
                    const ('', 'Choose an output'),
                    for (final item in outputs)
                      ('${item['id']}', '${item['name']}'),
                  ],
                  onChanged: busy || outputs.isEmpty
                      ? null
                      : (id) {
                          _edit((config) => config.outputDeviceId = id);
                          _apply();
                        },
                ),
              ),
              if (endpoint != null) ...[
                const SizedBox(height: AppDesign.spaceXs),
                ConsoleText(
                  '${endpoint['channels'] is num ? endpoint['channels'] : '?'} '
                  'channels · ${endpoint['sample_rate'] is num ? endpoint['sample_rate'] : '?'} Hz',
                  role: ConsoleTextRole.caption,
                  tone: ConsoleTextTone.muted,
                ),
              ],
            ],
          ),
        ),
        const SizedBox(height: AppDesign.spaceMd),
        ConsolePanel(
          padding: EdgeInsets.zero,
          child: Column(
            children: [
              ConsolePreferenceRow(
                label: 'Start automatically',
                description: 'Resume monitoring when the recorder computer starts OpenFader.',
                trailing: ConsoleToggle(
                  label: 'Start monitoring automatically',
                  value: config.autoStart,
                  onChanged: busy
                      ? null
                      : (value) {
                          _edit((config) => config.autoStart = value);
                          _apply();
                        },
                ),
              ),
              Divider(height: 1, color: p.line),
              ConsolePreferenceRow(
                label: 'Mute monitor output',
                description: 'Keeps the endpoint open and silent.',
                trailing: ConsoleToggle(
                  label: 'Mute monitor output',
                  value: config.muted,
                  onChanged: busy
                      ? null
                      : (value) {
                          _edit((config) => config.muted = value);
                          _apply();
                        },
                ),
              ),
              Divider(height: 1, color: p.line),
              Padding(
                padding: const EdgeInsets.symmetric(
                  horizontal: AppDesign.spaceLg,
                  vertical: AppDesign.spaceSm,
                ),
                child: _DbSlider(
                  label: 'Master gain',
                  value: config.masterGainDb,
                  enabled: !busy,
                  onChanged: (value) =>
                      _edit((config) => config.masterGainDb = value),
                  onChangeEnd: (_) => _apply(),
                ),
              ),
            ],
          ),
        ),
        const SizedBox(height: AppDesign.spaceMd),
        ConsolePanel(
          child: Column(
            crossAxisAlignment: CrossAxisAlignment.stretch,
            children: [
              Row(
                children: [
                  const Expanded(
                    child: ConsoleText(
                      'Levels',
                      role: ConsoleTextRole.rowLabel,
                      weight: FontWeight.w600,
                    ),
                  ),
                  ConsoleText(
                    active ? 'Live' : 'Idle',
                    role: ConsoleTextRole.caption,
                    tone: active
                        ? ConsoleTextTone.success
                        : ConsoleTextTone.muted,
                  ),
                ],
              ),
              const SizedBox(height: AppDesign.spaceXs),
              _PeakMeter(
                label: 'L',
                peak: _number(monitor['peak_left']),
                muted: config.muted,
              ),
              const SizedBox(height: AppDesign.spaceXs),
              _PeakMeter(
                label: 'R',
                peak: _number(monitor['peak_right']),
                muted: config.muted,
              ),
              const SizedBox(height: AppDesign.spaceXs),
              ConsoleText(
                active
                    ? 'Peaks are reported by the host output stream.'
                    : 'Peaks appear while monitoring is active.',
                role: ConsoleTextRole.caption,
                tone: ConsoleTextTone.muted,
              ),
            ],
          ),
        ),
        const SizedBox(height: AppDesign.spaceMd),
        ConsolePanel(
          child: Column(
            crossAxisAlignment: CrossAxisAlignment.stretch,
            children: [
              Row(
                children: [
                  const Expanded(
                    child: ConsoleText(
                      'Input channels',
                      role: ConsoleTextRole.rowLabel,
                      weight: FontWeight.w600,
                    ),
                  ),
                  ConsoleText(
                    '$enabled of ${config.channels.length} enabled',
                    role: ConsoleTextRole.caption,
                    tone: ConsoleTextTone.muted,
                  ),
                ],
              ),
              const SizedBox(height: AppDesign.spaceXs),
              ConsoleText(
                config.channels.isEmpty
                    ? 'Choose an audio interface with inputs in Audio setup.'
                    : 'Every input starts disabled. A stereo pair preset enables '
                          'that pair only; gains and pans are kept when you '
                          'change the selection.',
                role: ConsoleTextRole.caption,
                tone: ConsoleTextTone.muted,
              ),
              if (_needsReview) ...[
                const SizedBox(height: AppDesign.spaceXs),
                const ConsoleText(
                  'The interface input count changed. Review the channel list, '
                  'then save the monitor settings.',
                  role: ConsoleTextRole.caption,
                  tone: ConsoleTextTone.warning,
                ),
              ],
              if (config.channels.isNotEmpty) ...[
                const SizedBox(height: AppDesign.spaceSm),
                Wrap(
                  spacing: AppDesign.spaceXs,
                  runSpacing: AppDesign.spaceXs,
                  crossAxisAlignment: WrapCrossAlignment.center,
                  children: [
                    ConsoleButton(
                      label: 'All off',
                      onPressed: busy || enabled == 0
                          ? null
                          : () {
                              _edit((config) {
                                for (final channel in config.channels) {
                                  channel.enabled = false;
                                }
                              });
                              _apply();
                            },
                    ),
                    for (final pair in pairs)
                      ConsoleButton(
                        label: pair.$2,
                        selected: selectedPair == pair.$3,
                        onPressed: busy
                            ? null
                            : () {
                                _edit((config) {
                                  for (
                                    var index = 0;
                                    index < config.channels.length;
                                    index++
                                  ) {
                                    config.channels[index].enabled =
                                        index == pair.$1 ||
                                        index == pair.$1 + 1;
                                  }
                                });
                                _apply();
                              },
                      ),
                  ],
                ),
              ],
              const SizedBox(height: AppDesign.spaceXs),
              for (var index = 0; index < config.channels.length; index++) ...[
                if (index > 0) Divider(height: 1, color: p.line),
                _ChannelEditor(
                  index: index,
                  name: names[index],
                  channel: config.channels[index],
                  busy: busy,
                  onEnabled: (value) {
                    _edit((config) {
                      config.channels[index].enabled = value;
                    });
                    _apply();
                  },
                  onGain: (value) =>
                      _edit((config) => config.channels[index].gainDb = value),
                  onGainEnd: (_) => _apply(),
                  onPan: (value) =>
                      _edit((config) => config.channels[index].pan = value),
                  onPanEnd: (_) => _apply(),
                ),
              ],
            ],
          ),
        ),
        const SizedBox(height: AppDesign.spaceMd),
        Align(
          alignment: Alignment.centerLeft,
          child: ConsoleButton(
            label: _showDiagnostics ? 'Hide diagnostics' : 'Diagnostics',
            icon: Icons.monitor_heart_outlined,
            selected: _showDiagnostics,
            onPressed: () =>
                setState(() => _showDiagnostics = !_showDiagnostics),
          ),
        ),
        if (_showDiagnostics) ...[
          const SizedBox(height: AppDesign.spaceXs),
          ConsolePanel(
            child: Column(
              crossAxisAlignment: CrossAxisAlignment.stretch,
              children: [
                ConsoleText(
                  'Counters come from the host output stream. Missing values '
                  'stay blank rather than showing invented telemetry.',
                  role: ConsoleTextRole.caption,
                  tone: ConsoleTextTone.muted,
                ),
                const SizedBox(height: AppDesign.spaceSm),
                _DiagnosticRow(
                  label: 'Dropped frames',
                  value: _counter(monitor['dropped_frames']),
                ),
                _DiagnosticRow(
                  label: 'Underrun frames',
                  value: _counter(monitor['underrun_frames']),
                ),
                _DiagnosticRow(
                  label: 'Clipped frames',
                  value: _counter(monitor['clipped_frames']),
                ),
                _DiagnosticRow(
                  label: 'Queued frames',
                  value: _counter(monitor['queue_frames']),
                ),
                _DiagnosticRow(
                  label: 'Clock drift',
                  value: _drift(monitor['drift_ppm']),
                ),
              ],
            ),
          ),
        ],
        const SizedBox(height: AppDesign.spaceMd),
        Wrap(
          spacing: AppDesign.spaceSm,
          runSpacing: AppDesign.spaceXs,
          crossAxisAlignment: WrapCrossAlignment.center,
          children: [
            ConsoleButton(
              label: active ? 'Stop monitoring' : 'Start monitoring',
              variant: active
                  ? ConsoleButtonVariant.danger
                  : ConsoleButtonVariant.primary,
              size: ConsoleButtonSize.regular,
              onPressed: busy
                  ? null
                  : active
                  ? _stop
                  : ready
                  ? () => _apply(startAfter: true)
                  : null,
            ),
            if (_dirty && config.outputDeviceId.isNotEmpty)
              ConsoleButton(
                label: _saving ? 'Saving…' : 'Save settings',
                size: ConsoleButtonSize.regular,
                onPressed: busy ? null : _apply,
              ),
          ],
        ),
        if (startReason != null && !active) ...[
          const SizedBox(height: AppDesign.spaceXs),
          ConsoleText(
            startReason,
            role: ConsoleTextRole.caption,
            tone: ConsoleTextTone.muted,
          ),
        ],
      ],
    );
  }
}

class _ChannelEditor extends StatelessWidget {
  const _ChannelEditor({
    required this.index,
    required this.name,
    required this.channel,
    required this.busy,
    required this.onEnabled,
    required this.onGain,
    required this.onGainEnd,
    required this.onPan,
    required this.onPanEnd,
  });

  final int index;
  final String? name;
  final _MonitorChannel channel;
  final bool busy;
  final ValueChanged<bool> onEnabled;
  final ValueChanged<double> onGain;
  final ValueChanged<double> onGainEnd;
  final ValueChanged<double> onPan;
  final ValueChanged<double> onPanEnd;

  @override
  Widget build(BuildContext context) {
    return Padding(
      padding: const EdgeInsets.symmetric(vertical: AppDesign.spaceSm),
      child: Column(
        crossAxisAlignment: CrossAxisAlignment.stretch,
        children: [
          Row(
            children: [
              Expanded(
                child: ConsoleText(
                  name == null || name!.isEmpty
                      ? 'Input ${index + 1}'
                      : '${index + 1} · $name',
                  maxLines: 1,
                  overflow: TextOverflow.ellipsis,
                  tone: channel.enabled
                      ? ConsoleTextTone.normal
                      : ConsoleTextTone.muted,
                ),
              ),
              const SizedBox(width: AppDesign.spaceSm),
              ConsoleToggle(
                label: 'Monitor input ${index + 1}',
                value: channel.enabled,
                onChanged: busy ? null : onEnabled,
              ),
            ],
          ),
          if (channel.enabled) ...[
            const SizedBox(height: AppDesign.spaceXs),
            _DbSlider(
              label: 'Gain',
              value: channel.gainDb,
              enabled: !busy,
              onChanged: onGain,
              onChangeEnd: onGainEnd,
            ),
            _PanSlider(
              value: channel.pan,
              enabled: !busy,
              onChanged: onPan,
              onChangeEnd: onPanEnd,
            ),
          ] else
            Padding(
              padding: const EdgeInsets.only(top: AppDesign.spaceXs),
              child: ConsoleText(
                'Off',
                role: ConsoleTextRole.caption,
                tone: ConsoleTextTone.subtle,
              ),
            ),
        ],
      ),
    );
  }
}

class _DbSlider extends StatelessWidget {
  const _DbSlider({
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
    return Row(
      children: [
        SizedBox(
          width: 72,
          child: ConsoleText(
            label,
            role: ConsoleTextRole.caption,
            tone: ConsoleTextTone.muted,
          ),
        ),
        Expanded(
          child: _sliderTheme(
            context,
            Slider(
              value: clamped,
              min: _min,
              max: _max,
              label: '${clamped.toStringAsFixed(1)} dB',
              onChanged: enabled ? onChanged : null,
              onChangeEnd: onChangeEnd,
            ),
          ),
        ),
        SizedBox(
          width: 64,
          child: ConsoleText(
            '${clamped.toStringAsFixed(1)} dB',
            role: ConsoleTextRole.caption,
            tone: ConsoleTextTone.muted,
            textAlign: TextAlign.right,
          ),
        ),
      ],
    );
  }
}

class _PanSlider extends StatelessWidget {
  const _PanSlider({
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
    return Row(
      children: [
        const SizedBox(
          width: 72,
          child: ConsoleText(
            'Pan',
            role: ConsoleTextRole.caption,
            tone: ConsoleTextTone.muted,
          ),
        ),
        Expanded(
          child: _sliderTheme(
            context,
            Slider(
              value: clamped,
              min: -1,
              max: 1,
              label: _panLabel(clamped),
              onChanged: enabled ? onChanged : null,
              onChangeEnd: onChangeEnd,
            ),
          ),
        ),
        SizedBox(
          width: 64,
          child: ConsoleText(
            _panLabel(clamped),
            role: ConsoleTextRole.caption,
            tone: ConsoleTextTone.muted,
            textAlign: TextAlign.right,
          ),
        ),
      ],
    );
  }
}

Widget _sliderTheme(BuildContext context, Widget slider) {
  final p = ConsolePalette.of(context);
  return SliderTheme(
    data: SliderTheme.of(context).copyWith(
      trackHeight: 3,
      activeTrackColor: p.accent,
      inactiveTrackColor: p.lineCtl,
      thumbColor: p.accent,
      overlayColor: p.accent.withValues(alpha: .12),
      valueIndicatorColor: p.chip,
      valueIndicatorTextStyle: consoleTextStyle(
        context,
        ConsoleTextRole.caption,
        tone: ConsoleTextTone.normal,
      ),
    ),
    child: slider,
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
