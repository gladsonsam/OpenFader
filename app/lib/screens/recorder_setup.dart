import 'dart:convert';
import 'dart:math';

import 'package:material_ui/material_ui.dart';

import '../ui/console.dart';
import 'recorder.dart';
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

  RecorderStore get store => widget.store;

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
            listenable: store,
            builder: (context, _) => Column(
              crossAxisAlignment: CrossAxisAlignment.stretch,
              children: [
                _header(context),
                Divider(height: 1, color: p.line),
                _statusLine(context),
                Divider(height: 1, color: p.line),
                Padding(
                  padding: AppDesign.panelPadding,
                  child: ConsoleTabStrip<RecorderSetupTab>(
                    tabs: const [
                      (RecorderSetupTab.interface, 'Interface'),
                      (RecorderSetupTab.inputs, 'Inputs'),
                      (RecorderSetupTab.monitor, 'Monitor'),
                    ],
                    selected: _tab,
                    onSelected: (tab) => setState(() => _tab = tab),
                  ),
                ),
                Divider(height: 1, color: p.line),
                Expanded(
                  child: KeyedSubtree(
                    key: ValueKey(_tab),
                    child: SingleChildScrollView(
                      padding: AppDesign.panelPadding,
                      child: switch (_tab) {
                        RecorderSetupTab.interface => _interfaceTab(context),
                        RecorderSetupTab.inputs => _inputsTab(context),
                        RecorderSetupTab.monitor => RecorderMonitorPanel(
                          store: store,
                          section: RecorderMonitorSection.output,
                        ),
                      },
                    ),
                  ),
                ),
              ],
            ),
          ),
        ),
      ),
    );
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
      icon = Icons.check_circle_outline;
      iconColor = p.accent;
      message = 'Ready to record $inputs ${inputs == 1 ? 'input' : 'inputs'}';
      final free = _freeLabel(s['disk_free_bytes']);
      if (free != null) {
        trailing = ConsoleText(
          '$free free',
          role: ConsoleTextRole.caption,
          tone: ConsoleTextTone.muted,
          maxLines: 1,
        );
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
            right: AppDesign.spaceXs,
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
              if (trailing != null) const SizedBox(width: AppDesign.spaceSm),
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
          color: selected ? p.selectionFill : Colors.transparent,
          child: InkWell(
            onTap: enabled && !selected ? () => _selectDevice(id) : null,
            child: ConstrainedBox(
              constraints: const BoxConstraints(
                minHeight: AppDesign.controlHeight,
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
                            role: ConsoleTextRole.rowLabel,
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

  Widget _tile(
    BuildContext context, {
    required IconData icon,
    required String label,
    required Widget value,
    Widget? trailing,
  }) {
    final p = ConsolePalette.of(context);
    return DecoratedBox(
      decoration: BoxDecoration(
        borderRadius: BorderRadius.circular(AppDesign.panelRadius),
        border: Border.all(color: p.linePanel),
      ),
      child: Padding(
        padding: AppDesign.controlPadding,
        child: Row(
          spacing: AppDesign.spaceSm,
          children: [
            Icon(icon, size: AppDesign.iconSize, color: p.mutedText),
            Expanded(
              child: Column(
                crossAxisAlignment: CrossAxisAlignment.start,
                mainAxisSize: MainAxisSize.min,
                children: [
                  ConsoleText(
                    label,
                    role: ConsoleTextRole.smallLabel,
                    tone: ConsoleTextTone.muted,
                    maxLines: 1,
                  ),
                  value,
                ],
              ),
            ),
            ?trailing,
          ],
        ),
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
                'Audio interface',
                role: ConsoleTextRole.rowLabel,
                weight: FontWeight.w600,
              ),
            ),
            ConsoleIconButton(
              label: 'Refresh interfaces',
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
              border: Border.all(color: p.linePanel),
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
        ConsoleFeedback(message: store.error),
        if (s['device_scan_error'] != null)
          RecorderNotice('${s['device_scan_error']}'),
        Row(
          crossAxisAlignment: CrossAxisAlignment.start,
          spacing: AppDesign.spaceMd,
          children: [
            Expanded(
              child: _tile(
                context,
                icon: Icons.storage_outlined,
                label: 'Disk free',
                value: Row(
                  spacing: AppDesign.spaceMd,
                  children: [
                    ConsoleText(
                      _freeLabel(free) ?? 'Unknown',
                      role: ConsoleTextRole.rowLabel,
                      weight: FontWeight.w600,
                      maxLines: 1,
                    ),
                    if (remaining != null)
                      Expanded(
                        child: ConsoleText(
                          remaining,
                          role: ConsoleTextRole.smallLabel,
                          tone: ConsoleTextTone.muted,
                          maxLines: 1,
                          overflow: TextOverflow.ellipsis,
                        ),
                      ),
                  ],
                ),
              ),
            ),
            if (currentGainDb != null)
              Expanded(
                child: _tile(
                  context,
                  icon: Icons.volume_up,
                  label: 'Take gain',
                  value: ConsoleText(
                    '$currentGainDb dB',
                    role: ConsoleTextRole.rowLabel,
                    weight: FontWeight.w600,
                    maxLines: 1,
                  ),
                  trailing: ConsoleIconButton(
                    label: 'Adjust take gain',
                    onPressed: _canSelect ? gain?.onAdjust : null,
                    child: const Icon(Icons.tune),
                  ),
                ),
              ),
          ],
        ),
      ],
    );
  }

  Widget _inputsTab(BuildContext context) {
    final s = store.state;
    final recording = '${s['transport']}'.toLowerCase().contains('record');
    final soundcheck = '${s['input_mode']}'.toLowerCase().contains(
      'soundcheck',
    );
    final enabled = store.connected && !store.pending && s['available'] == true;
    return Column(
      crossAxisAlignment: CrossAxisAlignment.stretch,
      children: [
        if (s['selected_device_id'] != null) ...[
          Align(
            alignment: Alignment.centerLeft,
            child: ConsoleButton(
              variant: ConsoleButtonVariant.quiet,
              onPressed: enabled && !recording && !soundcheck
                  ? () => showConsoleDialog<void>(
                      context,
                      builder: (_) => _CaptureNamesDialog(store: store),
                    )
                  : null,
              icon: Icons.account_tree_outlined,
              label: 'Link channels & input names',
            ),
          ),
          // One line: the host's reason when automatic names are unavailable,
          // otherwise the current naming source.
          ConsoleText(
            s['capture_names_automatic'] != true
                ? 'Custom names are in use.'
                : s['channel_names_reason'] is String
                ? s['channel_names_reason'] as String
                : s['device_match_reason'] is String
                ? s['device_match_reason'] as String
                : 'Names follow the mixer’s USB patch.',
            role: ConsoleTextRole.caption,
            tone: ConsoleTextTone.muted,
          ),
          const SizedBox(height: AppDesign.spaceMd),
        ],
        RecorderMonitorPanel(
          store: store,
          section: RecorderMonitorSection.inputs,
        ),
      ],
    );
  }
}

class _CaptureNamesDialog extends StatefulWidget {
  const _CaptureNamesDialog({required this.store});
  final RecorderStore store;
  @override
  State<_CaptureNamesDialog> createState() => _CaptureNamesDialogState();
}

class _CaptureNamesDialogState extends State<_CaptureNamesDialog> {
  late final Map<String, dynamic>? _device;
  late final List<TextEditingController> _labels;
  bool _saving = false;
  bool _edited = false;
  String? _error;
  @override
  void initState() {
    super.initState();
    final s = widget.store.state;
    final device = widget.store.devices
        .where((d) => d['id'] == s['selected_device_id'])
        .firstOrNull;
    _device = device == null ? null : Map<String, dynamic>.of(device);
    final count = recorderChannelCount(
      device == null ? null : device['input_channels'],
    );
    final saved = s['capture_names_automatic'] == true
        ? s['channel_names']
        : s['capture_channel_names'];
    _labels = List.generate(
      count,
      (i) => TextEditingController(
        text:
            saved is List &&
                saved.length == count &&
                saved[i] is String &&
                (saved[i] as String).trim().isNotEmpty
            ? saved[i] as String
            : 'Input ${i + 1}',
      ),
    );
  }

  @override
  void dispose() {
    for (final label in _labels) {
      label.dispose();
    }
    super.dispose();
  }

  Future<void> _save() async {
    final store = widget.store;
    if (!_edited && store.state['capture_names_automatic'] == true) {
      Navigator.pop(context);
      return;
    }
    final device = store.devices
        .where((d) => d['id'] == _device?['id'])
        .firstOrNull;
    final names = _labels.map((c) => c.text.trim()).toList();
    if (_device == null ||
        device == null ||
        _labels.isEmpty ||
        [
          'id',
          'input_channels',
          'output_channels',
          'sample_rate',
        ].any((key) => device[key] != _device[key]) ||
        store.state['selected_device_id'] != _device['id'] ||
        store.state['transport'] != 'stopped' ||
        store.state['input_mode'] != 'live') {
      setState(
        () =>
            _error = 'The interface changed. Close and open input names again.',
      );
      return;
    }
    if (names.any(
      (name) =>
          name.isEmpty ||
          name.runes.length > 120 ||
          utf8.encode(name).length > 512 ||
          name.runes.any((c) => c < 32 || c >= 127 && c <= 159),
    )) {
      setState(
        () => _error = names.any((name) => name.isEmpty)
            ? 'Input ${names.indexWhere((name) => name.isEmpty) + 1} needs a name.'
            : 'Use up to 120 characters, without control characters.',
      );
      return;
    }
    setState(() {
      _saving = true;
      _error = null;
    });
    await store.command('set_capture_channel_names', {
      'device_id': _device['id'],
      'channel_names': names,
    });
    if (!mounted) return;
    if (store.error != null) {
      setState(() {
        _saving = false;
        _error = store.error;
      });
      return;
    }
    final saved = store.state['capture_channel_names'];
    if (saved is! List ||
        saved.length != names.length ||
        List.generate(
          names.length,
          (i) => saved[i] == names[i],
        ).contains(false)) {
      setState(() {
        _saving = false;
        _error = 'The recorder did not confirm these names. Try saving again.';
      });
      return;
    }
    Navigator.pop(context);
  }

  Future<void> _useAutoNames() async {
    if (_saving || _device == null) return;
    setState(() {
      _saving = true;
      _error = null;
    });
    await widget.store.command('set_capture_channel_names', {
      'device_id': _device['id'],
      'auto': true,
    });
    if (!mounted) return;
    if (widget.store.error != null ||
        widget.store.state['capture_names_automatic'] != true) {
      setState(() {
        _saving = false;
        _error =
            widget.store.error ??
            'The recorder did not confirm automatic names. Try again.';
      });
      return;
    }
    Navigator.pop(context);
  }

  Future<void> _chooseMixerInput(int input) async {
    var query = '';
    final inputs = widget.store.channelNames.entries.toList()
      ..sort((a, b) => a.key.compareTo(b.key));
    final name = await showConsoleDialog<String>(
      context,
      builder: (context) => StatefulBuilder(
        builder: (context, update) {
          final matches = inputs
              .where(
                (e) => '${e.key + 1} ${e.value}'.toLowerCase().contains(query),
              )
              .toList();
          return ConsoleDialog(
            title: 'Choose input channel, ${inputs.length} inputs',
            scrollable: false,
            content: SizedBox(
              width: 440,
              height: min(480, MediaQuery.sizeOf(context).height * .55),
              child: Column(
                children: [
                  TextField(
                    decoration: const InputDecoration(
                      hintText: 'Search by channel number or name',
                      prefixIcon: Icon(Icons.search),
                    ),
                    onChanged: (value) =>
                        update(() => query = value.trim().toLowerCase()),
                  ),
                  const SizedBox(height: 12),
                  Expanded(
                    child: matches.isEmpty
                        ? const Center(child: Text('No input channels match.'))
                        : ListView.builder(
                            itemCount: matches.length,
                            itemBuilder: (context, i) => ListTile(
                              title: Text(
                                '${matches[i].key + 1}, ${matches[i].value}',
                              ),
                              onTap: () =>
                                  Navigator.pop(context, matches[i].value),
                            ),
                          ),
                  ),
                ],
              ),
            ),
            actions: [
              ConsoleButton(
                variant: ConsoleButtonVariant.quiet,
                size: ConsoleButtonSize.regular,
                onPressed: () => Navigator.pop(context),
                label: 'Cancel',
              ),
            ],
          );
        },
      ),
    );
    if (!mounted || name == null) return;
    _labels[input].text = name;
    _edited = true;
  }

  @override
  Widget build(BuildContext context) {
    final p = ConsolePalette.of(context);
    final mixerNames =
        widget.store.channelNames.entries
            .where((e) => e.value.trim().isNotEmpty)
            .toList()
          ..sort((a, b) => a.key.compareTo(b.key));
    return ConsoleDialog(
      title: 'Input names and mixer mapping',
      scrollable: false,
      content: SizedBox(
        width: 520,
        height: min(480, MediaQuery.sizeOf(context).height * .55),
        child: Column(
          crossAxisAlignment: CrossAxisAlignment.stretch,
          children: [
            Text(
              '${_device?['name'] ?? 'No interface selected'}',
              style: TextStyle(color: p.text, fontWeight: FontWeight.w600),
            ),
            const SizedBox(height: 8),
            Text(
              'Auto follows the mixer’s USB patch. Names do not change routing.',
              style: TextStyle(color: p.mutedText),
            ),
            const SizedBox(height: 12),
            Align(
              alignment: Alignment.centerLeft,
              child: ConsoleButton(
                variant: ConsoleButtonVariant.quiet,
                onPressed: _saving ? null : _useAutoNames,
                icon: Icons.usb,
                label: 'Auto from USB patch',
              ),
            ),
            if (widget.store.state['channel_names_reason'] is String)
              Text(
                widget.store.state['channel_names_reason'] as String,
                style: TextStyle(color: p.mutedText),
              ),
            const SizedBox(height: 8),
            Expanded(
              child: ListView.builder(
                itemCount: _labels.length,
                itemBuilder: (context, i) => Padding(
                  padding: const EdgeInsets.only(bottom: 12),
                  child: Row(
                    children: [
                      SizedBox(
                        width: 60,
                        child: Text(
                          'Input ${i + 1}',
                          style: TextStyle(color: p.mutedText),
                        ),
                      ),
                      Expanded(
                        child: TextField(
                          controller: _labels[i],
                          onChanged: (_) => _edited = true,
                          enabled: !_saving,
                          decoration: const InputDecoration(
                            labelText: 'Recorded track name',
                          ),
                        ),
                      ),
                      if (mixerNames.isNotEmpty)
                        ConsoleIconButton(
                          label: 'Choose mixer input channel',
                          onPressed: _saving
                              ? null
                              : () => _chooseMixerInput(i),
                          child: const Icon(Icons.account_tree_outlined),
                        ),
                    ],
                  ),
                ),
              ),
            ),
            if (_error != null) RecorderNotice(_error!),
          ],
        ),
      ),
      actions: [
        ConsoleButton(
          variant: ConsoleButtonVariant.quiet,
          size: ConsoleButtonSize.regular,
          onPressed: _saving ? null : () => Navigator.pop(context),
          label: 'Cancel',
        ),
        ConsoleButton(
          variant: ConsoleButtonVariant.primary,
          size: ConsoleButtonSize.regular,
          onPressed: _saving || _labels.isEmpty ? null : _save,
          label: _saving ? 'Saving…' : 'Save input names',
        ),
      ],
    );
  }
}
