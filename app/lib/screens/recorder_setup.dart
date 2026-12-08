import 'dart:math';

import 'package:material_ui/material_ui.dart';

import '../ui/console.dart';
import 'recorder.dart';
import 'recorder_inputs.dart';
import 'recorder_monitor.dart';

/// Panel size caps. The panel keeps one size while switching tabs; only the
/// tab body scrolls.
const _panelMaxWidth = 720.0;
const _panelMaxHeight = 640.0;

enum RecorderSetupTab { interface, inputs, monitor }

/// Gain of the open, complete take. [onAdjust] is null when it cannot change.
class RecorderTakeGain {
  final num db;
  final String takeId;
  final VoidCallback? onAdjust;
  const RecorderTakeGain({
    required this.db,
    required this.takeId,
    this.onAdjust,
  });
}

/// Opens recording setup on [tab].
Future<void> showRecorderSetup(
  BuildContext context,
  RecorderStore store, {
  RecorderSetupTab tab = RecorderSetupTab.interface,
  RecorderTakeGain? takeGain,
}) => showConsoleDialog<void>(
  context,
  builder: (_) =>
      RecorderSetupPanel(store: store, initialTab: tab, takeGain: takeGain),
);

class RecorderSetupPanel extends StatefulWidget {
  final RecorderStore store;
  final RecorderSetupTab initialTab;
  final RecorderTakeGain? takeGain;
  const RecorderSetupPanel({
    super.key,
    required this.store,
    this.initialTab = RecorderSetupTab.interface,
    this.takeGain,
  });

  @override
  State<RecorderSetupPanel> createState() => _RecorderSetupPanelState();
}

class _RecorderSetupPanelState extends State<RecorderSetupPanel> {
  late RecorderSetupTab _tab = widget.initialTab;
  late RecorderMonitorController _monitor = RecorderMonitorController(
    widget.store,
  );

  RecorderStore get store => widget.store;

  @override
  void didUpdateWidget(covariant RecorderSetupPanel oldWidget) {
    super.didUpdateWidget(oldWidget);
    if (oldWidget.store != widget.store) {
      _monitor.dispose();
      _monitor = RecorderMonitorController(widget.store);
    }
  }

  @override
  void dispose() {
    _monitor.dispose();
    super.dispose();
  }

  Map<String, dynamic>? get _selectedDevice {
    final selected = store.state['selected_device_id'];
    return store.devices.where((d) => d['id'] == selected).firstOrNull;
  }

  bool get _canSelect {
    final s = store.state;
    return store.connected &&
        !store.pending &&
        s['available'] == true &&
        s['input_mode'] == 'live' &&
        s['transport'] == 'stopped';
  }

  String? get _selectReason {
    final s = store.state;
    if (!store.connected) return 'Reconnect the recorder computer first.';
    if (s['available'] != true) return 'The recorder is unavailable.';
    if (s['transport'] != 'stopped') return 'Stop recording or playback first.';
    if (s['input_mode'] != 'live') return 'Return to live inputs first.';
    if (store.pending) return 'Wait for the current operation.';
    return null;
  }

  @override
  Widget build(BuildContext context) {
    final p = ConsolePalette.of(context);
    final media = MediaQuery.of(context);
    final width = min(
      _panelMaxWidth,
      media.size.width - media.padding.horizontal - 2 * AppDesign.spaceLg,
    );
    final height = min(
      _panelMaxHeight,
      media.size.height - media.padding.vertical - 2 * AppDesign.spaceLg,
    );
    return Center(
      child: SizedBox(
        width: max(0, width),
        height: max(0, height),
        child: Material(
          animationDuration: Duration.zero,
          color: p.panel,
          shape: RoundedRectangleBorder(
            borderRadius: AppDesign.radius,
            side: BorderSide(color: p.linePanel),
          ),
          clipBehavior: Clip.antiAlias,
          child: ListenableBuilder(
            listenable: Listenable.merge([store, _monitor]),
            builder: (context, _) => Column(
              crossAxisAlignment: CrossAxisAlignment.stretch,
              children: [
                _header(context),
                Divider(height: 1, color: p.line),
                _statusLine(context),
                Divider(height: 1, color: p.line),
                Padding(
                  // Tab icons line up with the title and status icon.
                  padding: const EdgeInsets.symmetric(
                    horizontal: AppDesign.spaceXs,
                  ),
                  child: ConsoleTabBar<RecorderSetupTab>(
                    tabs: [
                      (RecorderSetupTab.interface, Icons.usb, 'Interface'),
                      (RecorderSetupTab.inputs, Icons.grid_view, 'Inputs'),
                      (
                        RecorderSetupTab.monitor,
                        _monitor.active ? Icons.headphones : Icons.headset,
                        'Monitor',
                      ),
                    ],
                    selected: _tab,
                    onSelected: (tab) => setState(() => _tab = tab),
                  ),
                ),
                Divider(height: 1, color: p.line),
                Expanded(
                  child: KeyedSubtree(
                    key: ValueKey(_tab),
                    child: _body(context),
                  ),
                ),
              ],
            ),
          ),
        ),
      ),
    );
  }

  /// The Inputs tab scrolls only its grid; an unavailable Monitor tab centers
  /// its state; everything else scrolls as one column.
  Widget _body(BuildContext context) {
    final unavailable = _monitor.unavailableReason;
    return switch (_tab) {
      RecorderSetupTab.inputs => Padding(
        padding: AppDesign.panelPadding,
        child: RecorderInputsTab(monitor: _monitor),
      ),
      RecorderSetupTab.monitor when unavailable != null => ConsoleStatus(
        icon: Icons.headset_off,
        label: 'Monitor output unavailable',
        detail: unavailable,
        framed: false,
      ),
      RecorderSetupTab.monitor => SingleChildScrollView(
        padding: AppDesign.panelPadding,
        child: RecorderMonitorPanel(controller: _monitor),
      ),
      RecorderSetupTab.interface => SingleChildScrollView(
        padding: AppDesign.panelPadding,
        child: _interfaceTab(context),
      ),
    };
  }

  Widget _header(BuildContext context) {
    return ConstrainedBox(
      constraints: const BoxConstraints(
        minHeight: AppDesign.controlBarMinHeight,
      ),
      child: Padding(
        // Title lines up with the tab strip; the close glyph with its edge.
        padding: const EdgeInsets.only(
          left: AppDesign.spaceMd,
          right: AppDesign.spaceXs,
        ),
        child: Row(
          children: [
            const Expanded(
              child: ConsoleText(
                'Recording setup',
                role: ConsoleTextRole.sectionTitle,
                maxLines: 1,
              ),
            ),
            ConsoleIconButton(
              label: 'Close recording setup',
              onPressed: () => Navigator.pop(context),
              child: const Icon(Icons.close),
            ),
          ],
        ),
      ),
    );
  }

  Future<void> _selectDevice(String id) async {
    if (id == store.state['selected_device_id'] ||
        !_canSelect ||
        !store.devices.any((d) => d['id'] == id)) {
      return;
    }
    await store.command('select_device', {'device_id': id});
  }

  static String? _freeLabel(Object? bytes) =>
      bytes is num ? '${(bytes / 1073741824).toStringAsFixed(1)} GB' : null;

  /// Fixed-height line shared by all tabs: the first applicable condition.
  Widget _statusLine(BuildContext context) {
    final p = ConsolePalette.of(context);
    final s = store.state;
    final device = _selectedDevice;
    final transport = '${s['transport'] ?? 'stopped'}';
    final mode = '${s['input_mode'] ?? 'live'}';
    final scanning = s['device_scan_pending'] == true;
    final inputs = (device?['input_channels'] as num?)?.toInt() ?? 0;
    final canRefresh = !store.pending && store.connected && !scanning;
    final onInterface = _tab == RecorderSetupTab.interface;

    var icon = Icons.info_outline;
    var iconColor = p.mutedText;
    String message;
    String? fixLabel;
    VoidCallback? fix;
    Widget? trailing;

    if (!store.connected) {
      icon = Icons.cloud_off_outlined;
      message = 'Recorder computer disconnected';
    } else if (scanning) {
      icon = Icons.sync;
      message = 'Scanning interfaces';
    } else if (s['device_scan_error'] != null && store.devices.isEmpty) {
      icon = Icons.error_outline;
      message = 'Interface scan failed';
      fixLabel = 'Refresh';
      fix = canRefresh ? store.refreshDevices : null;
    } else if (store.devices.isEmpty) {
      icon = Icons.usb_off;
      message = 'No interfaces found';
      fixLabel = 'Refresh';
      fix = canRefresh ? store.refreshDevices : null;
    } else if (device == null) {
      icon = Icons.settings_input_component_outlined;
      message = 'No interface selected';
      if (!onInterface) {
        fixLabel = 'Choose';
        fix = () => setState(() => _tab = RecorderSetupTab.interface);
      }
    } else if (s['device_restore_reason'] != null) {
      message = '${s['device_restore_reason']}';
    } else if (transport == 'recording') {
      icon = Icons.lock_outline;
      message = 'Recording. Setup is locked';
    } else if (transport != 'stopped') {
      icon = Icons.lock_outline;
      message = 'Playback active. Setup is locked';
    } else if (mode != 'live') {
      icon = Icons.lock_outline;
      message = 'Soundcheck active. Return to live to change setup';
    } else if (inputs <= 0) {
      icon = Icons.usb_off;
      message = 'This interface has no inputs';
      if (!onInterface) {
        fixLabel = 'Choose';
        fix = () => setState(() => _tab = RecorderSetupTab.interface);
      }
    } else {
      final monitored = _monitor.monitoredCount;
      if (_monitor.active) {
        icon = Icons.headphones;
        message =
            'Monitoring $monitored '
            '${monitored == 1 ? 'input' : 'inputs'}';
      } else {
        icon = Icons.check_circle_outline;
        message = 'Ready to record $inputs ${inputs == 1 ? 'input' : 'inputs'}';
      }
      iconColor = p.accent;
      final remaining = recorderRemainingLabel(
        s['disk_free_bytes'],
        inputs,
        s['sample_rate'] ?? device['sample_rate'],
      );
      final free = _freeLabel(s['disk_free_bytes']);
      final disk = remaining != null
          ? '$remaining on disk'
          : free != null
          ? '$free free'
          : null;
      if (disk != null) {
        trailing = ConsoleText(disk, tone: ConsoleTextTone.muted, maxLines: 1);
      }
    }
    return Semantics(
      liveRegion: true,
      container: true,
      child: SizedBox(
        height: AppDesign.touchTarget,
        child: Padding(
          padding: const EdgeInsets.only(
            left: AppDesign.spaceMd,
            right: AppDesign.spaceMd,
          ),
          child: Row(
            spacing: AppDesign.spaceSm,
            children: [
              Icon(icon, size: AppDesign.sectionTitle, color: iconColor),
              Expanded(
                child: ConsoleText(
                  message,
                  maxLines: 1,
                  overflow: TextOverflow.ellipsis,
                ),
              ),
              ?trailing,
              if (fixLabel != null)
                ConsoleButton(
                  size: ConsoleButtonSize.dense,
                  variant: ConsoleButtonVariant.quiet,
                  label: fixLabel,
                  onPressed: fix,
                ),
            ],
          ),
        ),
      ),
    );
  }

  Widget _deviceRow(BuildContext context, Map<String, dynamic> device) {
    final p = ConsolePalette.of(context);
    final id = '${device['id']}';
    final name = '${device['name']}';
    final selected = id == store.state['selected_device_id'];
    final reason = _canSelect ? null : _selectReason;
    final enabled = reason == null;
    final ins = (device['input_channels'] as num?)?.toInt() ?? 0;
    final outs = (device['output_channels'] as num?)?.toInt() ?? 0;
    final rate = device['sample_rate'];
    final kHz = rate is num
        ? '${(rate / 1000).toStringAsFixed(rate % 1000 == 0 ? 0 : 1)} kHz'
        : null;
    final detail = ['$ins in', if (outs > 0) '$outs out', ?kHz];
    final tone = enabled || selected
        ? ConsoleTextTone.normal
        : ConsoleTextTone.subtle;
    return Semantics(
      container: true,
      button: true,
      selected: selected,
      inMutuallyExclusiveGroup: true,
      enabled: enabled,
      label: name,
      value: detail.join(', '),
      hint: reason,
      excludeSemantics: true,
      onTap: enabled && !selected ? () => _selectDevice(id) : null,
      child: Tooltip(
        message: reason == null ? name : '$name\n$reason',
        child: Material(
          color: selected ? p.recorderOlive : p.chip,
          child: InkWell(
            onTap: enabled && !selected ? () => _selectDevice(id) : null,
            child: ConstrainedBox(
              constraints: const BoxConstraints(
                minHeight: AppDesign.toolbarCompactHeight,
              ),
              child: Padding(
                padding: AppDesign.controlPadding,
                child: Row(
                  spacing: AppDesign.spaceMd,
                  children: [
                    Icon(
                      selected
                          ? Icons.radio_button_checked
                          : Icons.radio_button_unchecked,
                      size: AppDesign.iconSize,
                      color: selected ? p.accent : p.mutedText,
                    ),
                    Expanded(
                      child: Column(
                        crossAxisAlignment: CrossAxisAlignment.start,
                        mainAxisSize: MainAxisSize.min,
                        children: [
                          ConsoleText(
                            name,
                            weight: FontWeight.w600,
                            tone: tone,
                            maxLines: 1,
                            overflow: TextOverflow.ellipsis,
                          ),
                          Row(
                            spacing: AppDesign.spaceMd,
                            children: [
                              for (final part in detail)
                                ConsoleText(
                                  part,
                                  role: ConsoleTextRole.smallLabel,
                                  tone: ConsoleTextTone.muted,
                                  maxLines: 1,
                                ),
                            ],
                          ),
                        ],
                      ),
                    ),
                  ],
                ),
              ),
            ),
          ),
        ),
      ),
    );
  }

  /// Raised summary tile: bold value over a muted detail line.
  Widget _tile(
    BuildContext context, {
    required IconData icon,
    required String value,
    String? detail,
    Widget? trailing,
  }) {
    final p = ConsolePalette.of(context);
    return Container(
      constraints: const BoxConstraints(
        minHeight: AppDesign.toolbarCompactHeight,
      ),
      padding: AppDesign.controlPadding,
      decoration: BoxDecoration(
        color: p.chip,
        borderRadius: BorderRadius.circular(AppDesign.panelRadius),
        border: Border.all(color: p.recorderBorder),
      ),
      child: Row(
        spacing: AppDesign.spaceMd,
        children: [
          Icon(icon, size: AppDesign.iconSize, color: p.mutedText),
          Expanded(
            child: Column(
              crossAxisAlignment: CrossAxisAlignment.start,
              mainAxisSize: MainAxisSize.min,
              children: [
                ConsoleText(
                  value,
                  weight: FontWeight.w600,
                  maxLines: 1,
                  overflow: TextOverflow.ellipsis,
                ),
                if (detail != null)
                  ConsoleText(
                    detail,
                    role: ConsoleTextRole.smallLabel,
                    tone: ConsoleTextTone.muted,
                    maxLines: 1,
                    overflow: TextOverflow.ellipsis,
                  ),
              ],
            ),
          ),
          ?trailing,
        ],
      ),
    );
  }

  Widget _interfaceTab(BuildContext context) {
    final p = ConsolePalette.of(context);
    final s = store.state;
    final device = _selectedDevice;
    final gain = widget.takeGain;
    final gainTake = gain == null
        ? null
        : store.takes.where((take) => take['id'] == gain.takeId).firstOrNull;
    final gainManifest = gainTake?['manifest'];
    final currentGainDb = gainManifest is Map
        ? gainManifest['audio_gain_db'] as num? ?? 0
        : gain?.db;
    final free = s['disk_free_bytes'] as num?;
    final rate = s['sample_rate'] ?? device?['sample_rate'];
    final inputs = (device?['input_channels'] as num?)?.toInt() ?? 0;
    final remaining = recorderRemainingLabel(free, inputs, rate);
    final devices = store.devices;
    return Column(
      crossAxisAlignment: CrossAxisAlignment.stretch,
      spacing: AppDesign.spaceMd,
      children: [
        Row(
          children: [
            const Expanded(
              child: ConsoleText(
                'CAPTURE DEVICE',
                role: ConsoleTextRole.caption,
                tone: ConsoleTextTone.muted,
                weight: FontWeight.w700,
                maxLines: 1,
              ),
            ),
            ConsoleIconButton(
              label: 'Refresh interfaces',
              filled: true,
              onPressed:
                  store.pending ||
                      !store.connected ||
                      s['device_scan_pending'] == true
                  ? null
                  : store.refreshDevices,
              child: const Icon(Icons.refresh),
            ),
          ],
        ),
        if (devices.isNotEmpty)
          DecoratedBox(
            decoration: BoxDecoration(
              borderRadius: BorderRadius.circular(AppDesign.panelRadius),
              border: Border.all(color: p.recorderBorder),
            ),
            child: ClipRRect(
              borderRadius: BorderRadius.circular(AppDesign.panelRadius),
              child: Column(
                crossAxisAlignment: CrossAxisAlignment.stretch,
                children: [
                  for (var i = 0; i < devices.length; i++) ...[
                    if (i > 0) Divider(height: 1, color: p.line),
                    _deviceRow(context, devices[i]),
                  ],
                ],
              ),
            ),
          ),
        if (store.error != null) ConsoleFeedback(message: store.error),
        if (s['device_scan_error'] != null)
          RecorderNotice('${s['device_scan_error']}'),
        Row(
          spacing: AppDesign.spaceSm,
          children: [
            Expanded(
              child: _tile(
                context,
                icon: Icons.storage_outlined,
                value: free == null
                    ? 'Disk space unknown'
                    : '${_freeLabel(free)} free',
                detail: remaining == null ? null : '$remaining at $inputs ch',
              ),
            ),
            if (currentGainDb != null)
              Expanded(
                child: _tile(
                  context,
                  icon: Icons.tune,
                  value: 'Take gain',
                  detail: 'Open take',
                  trailing: ConsoleButton(
                    size: ConsoleButtonSize.dense,
                    label: '$currentGainDb dB',
                    onPressed: _canSelect ? gain?.onAdjust : null,
                  ),
                ),
              ),
          ],
        ),
      ],
    );
  }
}
