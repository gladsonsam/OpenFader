import 'dart:io';
import 'dart:math';

import 'package:file_picker/file_picker.dart';
import 'package:flutter/foundation.dart' show kIsWeb;
import 'package:material_ui/material_ui.dart';

import '../core/file_dialog.dart';
import '../core/plain_error.dart';
import '../core/plugin_access.dart' show InsertStop;
import '../core/recorder_error.dart';
import '../mixer/components/stop_inserts.dart' show insertsStopped;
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
  InsertStop? insertStop,
}) => showConsoleDialog<void>(
  context,
  builder: (_) =>
      RecorderSetupPanel(
        store: store,
        initialTab: tab,
        takeGain: takeGain,
        insertStop: insertStop,
      ),
);

class RecorderSetupPanel extends StatefulWidget {
  final RecorderStore store;
  final RecorderSetupTab initialTab;
  final RecorderTakeGain? takeGain;

  /// A change of the folder stops live inserts first.
  final InsertStop? insertStop;
  const RecorderSetupPanel({
    super.key,
    required this.store,
    this.initialTab = RecorderSetupTab.interface,
    this.takeGain,
    this.insertStop,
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

  String? get _selectReason => recorderBusy(store);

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
                Padding(
                  // Tab icons line up with the title.
                  padding: const EdgeInsets.symmetric(
                    horizontal: AppDesign.spaceXs,
                  ),
                  child: ConsoleTabBar<RecorderSetupTab>(
                    tabs: [
                      (RecorderSetupTab.interface, Icons.usb, 'Interface'),
                      (RecorderSetupTab.inputs, Icons.grid_view, 'Inputs'),
                      if (_monitor.supported)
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
                Padding(
                  padding: AppDesign.panelPadding.copyWith(bottom: 0),
                  child: ConsoleSections(children: [_statusLine(context)]),
                ),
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

  /// An unavailable Monitor tab centers its state; everything else scrolls as
  /// one column.
  Widget _body(BuildContext context) {
    final unavailable = _monitor.unavailableReason;
    return switch (_tab) {
      RecorderSetupTab.inputs => RecorderInputsTab(monitor: _monitor),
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
          right: AppDesign.spaceMd - AppDesign.keyAir,
        ),
        child: Row(
          children: [
            const Expanded(
              child: ConsoleText(
                'Recording setup',
                role: ConsoleTextRole.sectionTitle,
                maxLines: 1,
                overflow: TextOverflow.ellipsis,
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

    // Two for each message or for none, so that the tabs keep their place.
    final lines = consoleLargeText(context) ? 2 : 1;
    var icon = Icons.info_outline;
    var iconColor = p.mutedText;
    String message;
    String? fixLabel;
    VoidCallback? fix;
    Widget? trailing;

    if (!store.connected) {
      icon = Icons.cloud_off_outlined;
      message = store.recorderComputer == null
          ? 'The recorder does not answer'
          : 'No connection to the recorder computer';
    } else if (scanning) {
      icon = Icons.sync;
      message = 'Searching for interfaces';
    } else if (s['device_scan_error'] != null && store.devices.isEmpty) {
      icon = Icons.error_outline;
      message = 'The search for interfaces failed';
      // The list of interfaces has this key itself.
      if (!onInterface) {
        fixLabel = 'Refresh';
        fix = canRefresh ? store.refreshDevices : null;
      }
    } else if (store.devices.isEmpty) {
      icon = Icons.usb_off;
      message = onInterface ? noRecorderInterface : 'No interfaces found';
      // The list of interfaces has this key itself.
      if (!onInterface) {
        fixLabel = 'Refresh';
        fix = canRefresh ? store.refreshDevices : null;
      }
    } else if (device == null) {
      icon = Icons.settings_input_component_outlined;
      message = 'No interface selected';
      if (!onInterface) {
        fixLabel = 'Choose';
        fix = () => setState(() => _tab = RecorderSetupTab.interface);
      }
    } else if (s['device_restore_reason'] != null) {
      message = recorderReason(s['device_restore_reason'])!;
    } else if (transport == 'recording') {
      icon = Icons.fiber_manual_record;
      message = 'Recording. Stop to change setup';
    } else if (transport != 'stopped') {
      icon = Icons.play_arrow;
      message = 'Playing. Stop to change setup';
    } else if (mode != 'live') {
      icon = Icons.tune;
      message = s['listening'] == true
          ? 'Close playback to change setup'
          : 'End the soundcheck to change setup';
    } else if (inputs <= 0) {
      icon = Icons.usb_off;
      message = 'This interface has no inputs';
      if (!onInterface) {
        fixLabel = 'Choose';
        fix = () => setState(() => _tab = RecorderSetupTab.interface);
      }
    } else if (_folder?['problem'] != null) {
      icon = Icons.error_outline;
      message = 'The recordings folder cannot be used';
      if (!onInterface) {
        fixLabel = 'Show';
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
      if (disk != null && !onInterface) {
        trailing = Flexible(
          child: ConsoleText(
            disk,
            tone: ConsoleTextTone.muted,
            textAlign: TextAlign.end,
            maxLines: lines,
            overflow: TextOverflow.ellipsis,
          ),
        );
      }
    }
    return Semantics(
      liveRegion: true,
      container: true,
      button: fix != null,
      child: InkWell(
        onTap: fix,
        child: Container(
          height: max(
            AppDesign.touchTarget,
            MediaQuery.textScalerOf(context).scale(AppDesign.body) *
                    AppDesign.textHeight *
                    lines +
                AppDesign.spaceSm,
          ),
          padding: const EdgeInsets.symmetric(horizontal: AppDesign.spaceMd),
          child: Row(
            spacing: AppDesign.spaceSm,
            children: [
              Icon(icon, size: AppDesign.sectionTitle, color: iconColor),
              Expanded(
                child: ConsoleText(
                  message,
                  maxLines: lines,
                  overflow: TextOverflow.ellipsis,
                ),
              ),
              ?trailing,
              if (fix != null) ...[
                ConsoleText(fixLabel!, weight: FontWeight.w600, maxLines: 1),
                ConsoleEndIcon(Icons.chevron_right, color: p.mutedText),
              ],
            ],
          ),
        ),
      ),
    );
  }

  /// Where new takes go. A recorder of an older version does not tell it.
  Map? get _folder => switch (store.state['recordings']) {
    final Map folder when folder['folder'] is String => folder,
    _ => null,
  };

  Future<void> _changeFolder(BuildContext anchor) async {
    if (_folder?['default'] == false) {
      final standard = await showAnchoredMenu<bool>(anchor, const [
        PopupMenuItem(value: false, child: Text('Choose folder')),
        PopupMenuItem(value: true, child: Text('Use standard folder')),
      ]);
      if (standard == null || !mounted || !_canSelect) return;
      if (standard) {
        if (!await insertsStopped(context, widget.insertStop) || !mounted) {
          return;
        }
        await store.command('set_recordings_folder', {'folder': null});
        return;
      }
    }
    final String? chosen;
    try {
      chosen = (await openDialog(
        () => FilePicker.pickDirectory(dialogTitle: 'Choose recordings folder'),
      ))?.toFilePath();
    } catch (error) {
      if (mounted) {
        showConsoleFeedback(context, plainError(error), problem: true);
      }
      return;
    }
    if (!mounted || chosen == null) return;
    // Something else can have begun while the dialog was open.
    if (!_canSelect) {
      showConsoleFeedback(
        context,
        _selectReason ?? recorderWaits,
        problem: true,
      );
      return;
    }
    if (!await insertsStopped(context, widget.insertStop) || !mounted) return;
    await store.command('set_recordings_folder', {'folder': chosen});
  }

  Widget _folderLine(BuildContext context, Map folder) {
    final change =
        !kIsWeb &&
        store.canAdminRemote &&
        folder['fixed'] != true &&
        (Platform.isMacOS || Platform.isWindows || Platform.isLinux);
    return Row(
      spacing: AppDesign.spaceSm,
      children: [
        Expanded(
          child: Column(
            crossAxisAlignment: CrossAxisAlignment.start,
            mainAxisSize: MainAxisSize.min,
            spacing: AppDesign.spaceXs,
            children: [
              const ConsoleText(
                'Recordings folder',
                maxLines: 1,
                overflow: TextOverflow.ellipsis,
              ),
              _PathText('${folder['folder']}'),
            ],
          ),
        ),
        if (change)
          Builder(
            builder: (anchor) => ConsoleKey(
              label: 'Change',
              semanticLabel: 'Change recordings folder',
              onPressed: _canSelect ? () => _changeFolder(anchor) : null,
              unavailableReason: _selectReason ?? recorderWaits,
            ),
          ),
      ],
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
    final onTap = enabled && !selected ? () => _selectDevice(id) : null;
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
      onTap: onTap,
      child: Material(
        color: Colors.transparent,
        child: InkWell(
          onTap: onTap,
          child: Container(
            // A line around the row shows the one in use.
            margin: const EdgeInsets.all(AppDesign.spaceXs / 2),
            foregroundDecoration: BoxDecoration(
              borderRadius: AppDesign.radius,
              border: selected
                  ? Border.all(color: p.selectedLine, width: p.selectedWidth)
                  : null,
            ),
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
                          maxLines: 3,
                          overflow: TextOverflow.ellipsis,
                        ),
                        Wrap(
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
    );
  }

  Widget _interfaceTab(BuildContext context) {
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
    final size = MediaQuery.sizeOf(context);
    final phone =
        size.width < AppDesign.phoneBreakpoint ||
        AppDesign.landscapePhone(size);
    final folder = phone ? null : _folder;
    final problem = _folder?['problem'];
    return Column(
      crossAxisAlignment: CrossAxisAlignment.stretch,
      spacing: AppDesign.spaceMd,
      children: [
        ConsoleSections(
          children: [
            Padding(
              padding: AppDesign.panelPadding.copyWith(
                top: AppDesign.spaceXs,
                bottom: AppDesign.spaceXs,
              ),
              child: ConsoleGroupTitle(
                'Audio interfaces',
                end: ConsoleKey(
                  label: 'Refresh',
                  semanticLabel: 'Refresh interfaces',
                  icon: Icons.refresh,
                  horizontalPadding: AppDesign.spaceSm,
                  onPressed:
                      store.pending ||
                          !store.connected ||
                          s['device_scan_pending'] == true
                      ? null
                      : store.refreshDevices,
                  unavailableReason: !store.connected
                      ? recorderGone(store)
                      : recorderWaits,
                ),
              ),
            ),
            for (final device in devices) _deviceRow(context, device),
            ConsoleFeedback(message: store.error),
            ConsoleFeedback(
              message: recorderReason(s['device_scan_error']),
              problem: true,
            ),
          ],
        ),
        ConsoleGroup(
          title: 'Disk space',
          note: problem != null
              ? recorderReason(problem)
              : free == null
              ? 'Unknown'
              : [
                  '${_freeLabel(free)} free',
                  if (remaining != null)
                    '$remaining with $inputs ${inputs == 1 ? 'input' : 'inputs'}',
                ].join(', '),
          children: [if (folder != null) _folderLine(context, folder)],
        ),
        if (currentGainDb != null)
          ConsoleGroup(
            title: 'Take gain',
            note: 'Of the open take',
            end: ConsoleKey(
              label: '$currentGainDb dB',
              semanticLabel: 'Take gain, $currentGainDb dB',
              onPressed: _canSelect ? gain?.onAdjust : null,
              unavailableReason: _selectReason,
            ),
          ),
      ],
    );
  }
}

/// The path of a folder on one line. What does not fit is left out in the
/// middle: the disk is at the start, and the end tells folders apart.
class _PathText extends StatelessWidget {
  const _PathText(this.path);
  final String path;

  @override
  Widget build(BuildContext context) {
    const role = ConsoleTextRole.smallLabel, tone = ConsoleTextTone.muted;
    final style = consoleTextStyle(context, role, tone: tone);
    return LayoutBuilder(
      builder: (context, box) {
        final painter = TextPainter(
          textDirection: TextDirection.ltr,
          textScaler: MediaQuery.textScalerOf(context),
          maxLines: 1,
        );
        bool fits(String text) {
          painter
            ..text = TextSpan(text: text, style: style)
            ..layout();
          return painter.width <= box.maxWidth;
        }

        final letters = path.characters;
        // A third of what is kept is the start.
        String short(int kept) {
          final start = kept ~/ 3;
          return '${letters.take(start)}…${letters.takeLast(kept - start)}';
        }

        var shown = path;
        if (!fits(path)) {
          var low = 0, high = letters.length - 1;
          while (low < high) {
            final middle = (low + high + 1) ~/ 2;
            if (fits(short(middle))) {
              low = middle;
            } else {
              high = middle - 1;
            }
          }
          shown = short(low);
        }
        painter.dispose();
        return Semantics(
          label: path,
          excludeSemantics: true,
          child: ConsoleText(
            shown,
            role: role,
            tone: tone,
            maxLines: 1,
            overflow: TextOverflow.ellipsis,
          ),
        );
      },
    );
  }
}
