import 'package:material_ui/material_ui.dart';

import '../core/plain_error.dart';
import '../core/access_limits.dart';
import '../ui/console.dart';
import 'settings_access_passcode.dart';

/// Reads only the injected policy contract; no engine or AppStore dependency.
class AccessLimitsDetail extends StatefulWidget {
  const AccessLimitsDetail({super.key, required this.store});
  final AccessLimitsStore store;

  @override
  State<AccessLimitsDetail> createState() => _AccessLimitsDetailState();
}

class _AccessLimitsDetailState extends State<AccessLimitsDetail> {
  bool _saving = false;
  String? _error;

  Future<void> _run(Future<void> Function() action) async {
    if (_saving) return;
    setState(() {
      _saving = true;
      _error = null;
    });
    try {
      await action();
    } catch (error) {
      if (mounted) {
        setState(() => _error = 'Could not save access policy. ${plainError(error)}');
      }
    } finally {
      if (mounted) setState(() => _saving = false);
    }
  }

  Future<void> _passcode(AccessPasscodeAction action) =>
      _run(() => editAccessPasscode(context, widget.store, action));

  @override
  Widget build(BuildContext context) {
    final palette = ConsolePalette.of(context);
    final options = widget.store.accessOptions;
    final locked = widget.store.accessLocked;
    final blocked = widget.store.blockedAccess;
    final titleStyle = TextStyle(
        fontFamily: AppDesign.font,
        fontSize: AppDesign.sectionTitle,
        fontWeight: FontWeight.w600,
        color: palette.text);
    final detailStyle = TextStyle(
        fontFamily: AppDesign.font, fontSize: AppDesign.body, color: palette.mutedText, height: 1.4);
    return DefaultTextStyle(
      style: TextStyle(fontFamily: AppDesign.font, color: palette.text, fontSize: AppDesign.controlLabel),
      child: Column(crossAxisAlignment: CrossAxisAlignment.stretch, children: [
        if (widget.store.serverAccessSummary case final summary?) ...[
          Padding(
              padding: const EdgeInsets.fromLTRB(
                  AppDesign.spaceMd, 0, AppDesign.spaceMd, AppDesign.spaceMd),
              child:
                  Text(summary, style: detailStyle.copyWith(color: palette.text))),
        ],
        ConsoleSections(children: [
          ConsolePreferenceRow(
            label: locked ? 'Limits locked' : 'Limits unlocked',
            trailing: ConsoleKey(
              label: locked ? 'Unlock' : 'Lock',
              icon: locked ? Icons.lock_open_outlined : Icons.lock_outline,
              onPressed: _saving
                  ? null
                  : () {
                      if (locked) {
                        _passcode(AccessPasscodeAction.unlock);
                      } else if (widget.store.accessHasPasscode) {
                        _run(widget.store.lockAccess);
                      } else {
                        _passcode(AccessPasscodeAction.set);
                      }
                    },
            ),
          ),
          if (!locked && widget.store.accessHasPasscode)
            ConsoleSectionRow(children: [
              Expanded(
                  child: ConsoleKey(
                      section: true,
                      label: 'Change passcode',
                      onPressed: _saving
                          ? null
                          : () => _passcode(AccessPasscodeAction.change))),
              Expanded(
                  child: ConsoleKey(
                      section: true,
                      label: 'Remove passcode',
                      onPressed: _saving
                          ? null
                          : () => _passcode(AccessPasscodeAction.remove))),
            ]),
        ]),
        const ConsoleSectionTitle('Restrict controls'),
        ConsoleFeedback(message: _error),
        ConsoleSections(children: [
          ConsoleSectionRow(children: [
            Expanded(
                child: ConsoleKey(
                    section: true,
                    label: 'Restrict all',
                    onPressed: _saving || locked
                        ? null
                        : () =>
                            _run(() => widget.store.setAllAccessBlocked(true)))),
            Expanded(
                child: ConsoleKey(
                    section: true,
                    label: 'Clear all',
                    onPressed: _saving || locked
                        ? null
                        : () => _run(
                            () => widget.store.setAllAccessBlocked(false)))),
          ]),
          for (final option in options)
            Tooltip(
              message: option.coverage,
              child: ConsolePreferenceRow(
                label: option.label,
                description: option.available ? null : 'Not currently available',
                trailing: ConsoleSwitch(
                  label: option.label,
                  value: blocked.contains(option.key),
                  onChanged: _saving ||
                          locked ||
                          (!option.available && !blocked.contains(option.key))
                      ? null
                      : (value) => _run(() =>
                          widget.store.setAccessBlocked(option.key, value)),
                ),
              ),
            ),
        ]),
        const SizedBox(height: AppDesign.spaceLg),
        ConsoleSections(children: [ExpansionTile(
          tilePadding:
              const EdgeInsets.symmetric(horizontal: AppDesign.spaceMd),
          childrenPadding: const EdgeInsets.fromLTRB(AppDesign.spaceMd, 0,
              AppDesign.spaceMd, AppDesign.spaceMd),
          title: Text('About access limits', style: titleStyle),
          children: [
            Text(
                'Limits apply only to this device and remain saved across mixers and offline sessions. The passcode protects these settings; it does not secure the mixer.\n\n'
                'Scene and show recalls, library changes, uploads and offline pushes are blocked while any limit is active. Restrict all and Clear all affect only controls available on the current mixer; other saved restrictions remain.\n\n'
                'If you forget the passcode, uninstall and reinstall the app to reset it. This can delete local mixes, presets and settings; export them first. Reset preferences and Reset all app data do not unlock it.\n\n'
                'Limits do not cover master routing beyond advertised output patches, oscillator, presets or shows as separate families, mute/view groups, group assignment, Masters, Overview, Devices, Settings or I/O Patchbay. Input routing covers advertised patches and source controls. Mic preamps cover input gain and 48V; trim and polarity are separate. Output patching covers advertised physical and USB send patches. Destination limits include advertised patch endpoints; individual limits require identified destinations. Stereo pairing follows the mixer’s reported pairs and link state. Input faders and group actions can still affect limited outputs; this is not mix isolation.',
                style: detailStyle),
          ],
        )]),
      ]),
    );
  }
}
