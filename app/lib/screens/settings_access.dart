import 'package:material_ui/material_ui.dart';

import '../core/plain_error.dart';
import '../core/access_limits.dart';
import '../ui/console.dart';
import 'settings_access_passcode.dart';

/// Reads only the injected policy contract; no engine or AppStore dependency.
class AccessLimitsDetail extends StatefulWidget {
  const AccessLimitsDetail({
    super.key,
    required this.store,
    required this.page,
  });
  final AccessLimitsStore store;

  /// Puts the rows on a page, with what is rarely needed in its menu.
  final Widget Function(List<ConsoleMoreAction> more, List<Widget> children)
  page;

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
        setState(
          () => _error = 'Could not save access policy. ${plainError(error)}',
        );
      }
    } finally {
      if (mounted) setState(() => _saving = false);
    }
  }

  Future<void> _passcode(AccessPasscodeAction action) =>
      _run(() => editAccessPasscode(context, widget.store, action));

  void _about() => showConsoleDialog<void>(
    context,
    builder: (_) => const ConsoleToolPanel(
      title: 'About access limits',
      children: [
        Flexible(
          child: SingleChildScrollView(
            child: ConsoleText(
              'Limits apply only to this device and remain saved across mixers and offline sessions. The passcode protects these settings; it does not secure the mixer.\n\n'
              'Scene and show recalls, library changes, uploads and offline pushes are blocked while any limit is active. Restrict all and Clear all affect only controls available on the current mixer; other saved restrictions remain.\n\n'
              'If you forget the passcode, uninstall and reinstall the app to reset it. This can delete local mixes, presets and settings; export them first. Reset preferences and Reset all app data do not unlock it.\n\n'
              'Limits do not cover master routing beyond advertised output patches, oscillator, presets or shows as separate families, mute/view groups, group assignment, Masters, Overview, Devices, Settings or I/O Patchbay. Input routing covers advertised patches and source controls. Mic preamps cover input gain and 48V; trim and polarity are separate. Output patching covers advertised physical and USB send patches. Destination limits include advertised patch endpoints; individual limits require identified destinations. Stereo pairing follows the mixer’s reported pairs and link state. Input faders and group actions can still affect limited outputs; this is not mix isolation.',
            ),
          ),
        ),
      ],
    ),
  );

  void _lock() {
    if (widget.store.accessLocked) {
      _passcode(AccessPasscodeAction.unlock);
    } else if (widget.store.accessHasPasscode) {
      _run(widget.store.lockAccess);
    } else {
      _passcode(AccessPasscodeAction.set);
    }
  }

  @override
  Widget build(BuildContext context) {
    final store = widget.store;
    final locked = store.accessLocked;
    final blocked = store.blockedAccess;
    // One that is on can be turned off without the mixer that has it.
    final options = [
      for (final option in store.accessOptions)
        if (option.available || blocked.contains(option.key)) option,
    ];
    return widget.page(
      [
        if (!locked && !_saving) ...[
          ConsoleMoreAction(
            'Restrict all',
            Icons.block,
            (_) => _run(() => store.setAllAccessBlocked(true)),
          ),
          ConsoleMoreAction(
            'Clear all',
            Icons.clear_all,
            (_) => _run(() => store.setAllAccessBlocked(false)),
          ),
          if (store.accessHasPasscode) ...[
            ConsoleMoreAction(
              'Change passcode',
              Icons.password,
              (_) => _passcode(AccessPasscodeAction.change),
            ),
            ConsoleMoreAction(
              'Remove passcode',
              Icons.no_encryption_outlined,
              (_) => _passcode(AccessPasscodeAction.remove),
            ),
          ],
        ],
        ConsoleMoreAction(
          'About access limits',
          Icons.info_outline,
          (_) => _about(),
        ),
      ],
      [
        if (store.serverAccessSummary case final summary?)
          Padding(
            padding: const EdgeInsets.symmetric(horizontal: AppDesign.spaceMd),
            child: ConsoleText(summary, tone: ConsoleTextTone.muted),
          ),
        ConsoleForm(
          rows: [
            ConsoleFormRow('Passcode', [
              ConsoleFormKey(
                locked
                    ? 'Unlock'
                    : store.accessHasPasscode
                    ? 'Lock'
                    : 'Set passcode',
                trailing: locked ? Icons.lock_open : Icons.lock_outline,
                onPressed: (_) => _lock(),
              ),
            ]),
            for (final (label, outputs) in const [
              ('Blocked', false),
              ('Blocked outputs', true),
            ])
              if (options.any((o) => o.key.startsWith('target:') == outputs))
                ConsoleFormRow(label, [
                  for (final option in options)
                    if (option.key.startsWith('target:') == outputs)
                      Semantics(
                        hint: option.coverage,
                        child: ConsoleFormKey(
                          option.label,
                          semanticLabel: 'Block ${option.label}',
                          on: blocked.contains(option.key),
                          tone: ConsoleKeyTone.danger,
                          unavailableReason: locked ? 'Unlock first' : null,
                          onPressed: (_) => _run(
                            () => store.setAccessBlocked(
                              option.key,
                              !blocked.contains(option.key),
                            ),
                          ),
                        ),
                      ),
                ]),
          ],
        ),
        ConsoleFeedback(message: _error),
      ],
    );
  }
}
