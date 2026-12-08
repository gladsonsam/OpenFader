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

  Future<void> _chooseInterface() async {
    final selected = store.state['selected_device_id'];
    final id = await showConsoleSelection<String>(
      context,
      title: 'Choose audio interface',
      selected: _selectedDevice?['id'] as String?,
      options: [
        for (final item in store.devices)
          ConsoleSelectionOption(
            value: '${item['id']}',
            label: '${item['name']}',
            detail:
                '${item['input_channels']} inputs, '
                '${item['output_channels']} outputs, ${item['sample_rate']} Hz',
          ),
      ],
    );
    if (id == null ||
        id == selected ||
        !mounted ||
        !_canSelect ||
        !store.devices.any((d) => d['id'] == id)) {
      return;
    }
    await store.command('select_device', {'device_id': id});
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
    final device = _selectedDevice;
    final reason = _selectReason;
    return ConstrainedBox(
      constraints: const BoxConstraints(
        minHeight: AppDesign.controlBarMinHeight,
      ),
      child: Padding(
        padding: const EdgeInsets.only(
          left: AppDesign.spaceLg,
          right: AppDesign.spaceXs,
        ),
        child: Row(
          spacing: AppDesign.spaceMd,
          children: [
            const ConsoleText(
              'Recording setup',
              role: ConsoleTextRole.sectionTitle,
              maxLines: 1,
            ),
            Expanded(
              child: Align(
                alignment: Alignment.centerLeft,
                child: _maybeTooltip(
                  reason,
                  ConsoleButton(
                    icon: device == null ? Icons.usb_off : Icons.usb,
                    label: device == null
                        ? 'No interface'
                        : '${device['name']}',
                    trailing: const Icon(Icons.expand_more),
                    onPressed: reason == null && store.devices.isNotEmpty
                        ? _chooseInterface
                        : null,
                  ),
                ),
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

  Widget _maybeTooltip(String? message, Widget child) =>
      message == null ? child : Tooltip(message: message, child: child);

  Widget _interfaceTab(BuildContext context) {
    final s = store.state;
    final device = _selectedDevice;
    final recording = '${s['transport']}'.toLowerCase().contains('record');
    final soundcheck = '${s['input_mode']}'.toLowerCase().contains(
      'soundcheck',
    );
    final gain = widget.takeGain;
    final gainTake = gain == null
        ? null
        : store.takes.where((take) => take['id'] == gain.takeId).firstOrNull;
    final gainManifest = gainTake?['manifest'];
    final currentGainDb = gainManifest is Map
        ? gainManifest['audio_gain_db'] as num? ?? 0
        : gain?.db;
    return Column(
      crossAxisAlignment: CrossAxisAlignment.stretch,
      children: [
        ConsolePanel(
          child: Column(
            crossAxisAlignment: CrossAxisAlignment.stretch,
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
                  ConsoleButton(
                    variant: ConsoleButtonVariant.quiet,
                    onPressed:
                        store.pending ||
                            !store.connected ||
                            s['device_scan_pending'] == true
                        ? null
                        : store.refreshDevices,
                    label: 'Refresh',
                    icon: Icons.refresh,
                  ),
                ],
              ),
              const SizedBox(height: AppDesign.spaceSm),
              if (store.devices.isEmpty)
                ConsoleText(
                  s['device_scan_error'] != null
                      ? 'Interface scan failed: ${s['device_scan_error']}. '
                            'Press Refresh to try again.'
                      : s['device_scan_pending'] == true
                      ? 'Scanning audio interfaces…'
                      : 'Connect an audio interface to the recorder computer, then refresh.',
                  tone: s['device_scan_error'] != null
                      ? ConsoleTextTone.warning
                      : ConsoleTextTone.muted,
                )
              else ...[
                if (device != null) ...[
                  ConsoleText('${device['name']}', weight: FontWeight.w600),
                  ConsoleText(
                    '${device['input_channels']} inputs, '
                    '${device['output_channels']} outputs, ${device['sample_rate']} Hz'
                    '${s['disk_free_bytes'] is num ? ', ${((s['disk_free_bytes'] as num) / 1073741824).toStringAsFixed(1)} GB free' : ''}',
                    tone: ConsoleTextTone.muted,
                  ),
                  const SizedBox(height: AppDesign.spaceSm),
                ],
                Align(
                  alignment: Alignment.centerLeft,
                  child: ConsoleButton(
                    label: device == null
                        ? 'Choose interface'
                        : 'Change interface',
                    onPressed: _canSelect ? _chooseInterface : null,
                  ),
                ),
                if (recording || soundcheck)
                  const ConsoleText(
                    'Stop recording or return to live to change the interface.',
                    role: ConsoleTextRole.caption,
                    tone: ConsoleTextTone.muted,
                  ),
              ],
              ConsoleFeedback(message: store.error),
            ],
          ),
        ),
        if (currentGainDb != null) ...[
          const SizedBox(height: AppDesign.spaceMd),
          Row(
            children: [
              const Expanded(
                child: ConsoleText(
                  'Take gain',
                  role: ConsoleTextRole.rowLabel,
                  weight: FontWeight.w600,
                ),
              ),
              ConsoleButton(
                label: '$currentGainDb dB',
                icon: Icons.volume_up,
                onPressed: _canSelect ? gain?.onAdjust : null,
              ),
            ],
          ),
        ],
        if (s['device_restore_reason'] != null) ...[
          const SizedBox(height: AppDesign.spaceSm),
          ConsoleText(
            '${s['device_restore_reason']}',
            tone: ConsoleTextTone.warning,
          ),
        ],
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
            if (_error != null) Text(_error!, style: TextStyle(color: p.amber)),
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
