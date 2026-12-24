import 'package:material_ui/material_ui.dart';

import '../core/stored_lan.dart';
import '../ui/console.dart';

Future<void> showStoredLan(BuildContext context, StoredLanStore store) =>
    showConsoleDialog<void>(context,
      barrierDismissible: false,
      builder: (_) => _StoredLanDialog(store),
    );

class _StoredLanDialog extends StatefulWidget {
  final StoredLanStore store;
  const _StoredLanDialog(this.store);

  @override
  State<_StoredLanDialog> createState() => _StoredLanDialogState();
}

class _StoredLanDialogState extends State<_StoredLanDialog> {
  final _ip = TextEditingController();
  final _mask = TextEditingController();
  final _gateway = TextEditingController();
  StoredLan? _snapshot;
  LanMode? _mode;
  LanValues? _review;
  bool _apply = false;
  bool _busy = true;
  bool _reading = true;
  String? _message;
  String? _recovery;

  @override
  void initState() {
    super.initState();
    _read();
  }

  @override
  void dispose() {
    widget.store.closeStoredLan();
    _ip.dispose();
    _mask.dispose();
    _gateway.dispose();
    super.dispose();
  }

  Future<void> _read() async {
    setState(() {
      _busy = true;
      _reading = true;
      _message = null;
      _recovery = null;
      _snapshot = null;
      _review = null;
      _apply = false;
    });
    try {
      final snapshot = await widget.store.readStoredLan();
      if (!mounted) return;
      _snapshot = snapshot;
      _mode = snapshot.stored.mode;
      _ip.text = snapshot.stored.address;
      _mask.text = snapshot.stored.mask;
      _gateway.text = snapshot.stored.gateway;
    } on LanException catch (error) {
      _message = error.message;
    } catch (_) {
      _message = 'Could not read network settings.';
    } finally {
      if (mounted) setState(() => _busy = false);
    }
  }

  Future<void> _save(StoredLan snapshot, LanValues desired, bool apply) async {
    if (_busy ||
        _review != desired ||
        _apply != apply ||
        !widget.store.lanIsCurrent(snapshot)) {
      return;
    }
    setState(() {
      _busy = true;
      _reading = false;
      if (apply) _recovery = _reconnect(desired);
    });
    try {
      final result = await widget.store.writeStoredLan(
        snapshot,
        desired,
        apply: apply,
      );
      _message = switch (result) {
        LanOutcome.stored => 'Stored values confirmed by the mixer. Apply was not requested.',
        LanOutcome.applyUnconfirmed =>
          'Stored values confirmed. The mixer did not confirm the apply.',
      };
    } on LanException catch (error) {
      _message = error.message;
    } catch (_) {
      _message = 'The mixer did not confirm that change. Check the mixer.';
    } finally {
      if (mounted) {
        setState(() {
          _busy = false;
          _snapshot = null;
          _review = null;
        });
      }
    }
  }

  LanValues _values(StoredLan snapshot) {
    // Preserve dormant fields when selecting DHCP.
    final auto = _mode == LanMode.dhcp;
    return (
      mode: _mode!,
      address: auto ? snapshot.stored.address : _ip.text.trim(),
      mask: auto ? snapshot.stored.mask : _mask.text.trim(),
      gateway: auto ? snapshot.stored.gateway : _gateway.text.trim(),
    );
  }

  static String _reconnect(LanValues config) => switch (config.mode) {
    LanMode.dhcp =>
      'Find the new address on the router, then scan in Connections.',
    LanMode.server =>
      'Connect directly by Ethernet, renew the computer’s DHCP lease and reconnect to ${config.address}.',
    LanMode.manual =>
      'Join the ${config.address} / ${config.mask} subnet and reconnect from Connections.',
  };

  @override
  Widget build(BuildContext context) => ListenableBuilder(
    listenable: widget.store,
    builder: (context, _) {
      final snapshot = _snapshot;
      // What was there stays, dimmed, until the mixer has answered.
      final current =
          snapshot != null && (_busy || widget.store.lanIsCurrent(snapshot));
      final review = _review;
      final apply = _apply;
      final values = current ? review ?? _values(snapshot) : null;
      final error = current ? values!.validate(snapshot.stored) : null;
      final changed = current && values != snapshot.stored;
      final palette = ConsolePalette.of(context);
      return PopScope<void>(
        canPop: !_busy || _reading,
        child: ConsoleDialog(
          title: review == null ? 'Network settings' : 'Review network settings',
          content: SizedBox(
            width: 400,
            child: _Held(busy: _busy, children: [
                if (snapshot == null && _busy)
                  const SizedBox.shrink()
                else if (!current) ...[
                  Text(
                    _message ??
                        widget.store.lanUnavailable ??
                        'Connection or access changed. Read again.',
                  ),
                  if (_recovery != null) Text(_recovery!),
                ] else ...[
                  _active(snapshot, palette),
                  if (review == null)
                    ..._editor(snapshot)
                  else
                    ..._confirmation(snapshot, review, palette),
                  if (!snapshot.editable)
                    const Text('View only')
                  else if (error != null)
                    Text(
                      error,
                      style: AppDesign.type(
                        AppDesign.body,
                        color: palette.amber,
                      ),
                    ),
                ],
              ]),
          ),
          actions: [
            ConsoleButton(label: current && review != null ? 'Back' : 'Close', variant: ConsoleButtonVariant.quiet, size: ConsoleButtonSize.regular, onPressed: _busy && !_reading
                  ? null
                  : () {
                      if (current && review != null) {
                        setState(() {
                          _review = null;
                          _apply = false;
                        });
                      } else {
                        Navigator.pop(context);
                      }
                    }),
            if (!_busy && !current && widget.store.lanUnavailable == null)
              ConsoleButton(label: 'Read again', onPressed: _read)
            else if (_busy || current && snapshot.editable)
              if (snapshot == null)
                const ConsoleButton(
                  label: 'Review',
                  variant: ConsoleButtonVariant.primary,
                  onPressed: null,
                )
              else if (review == null)
                ConsoleButton(
                  label: 'Review',
                  variant: ConsoleButtonVariant.primary,
                  onPressed: _busy || error != null || (!changed && !snapshot.canApply)
                      ? null
                      : () {
                          dropFieldFocus(context);
                          setState(() => _review = values);
                        },
                )
              else
                ConsoleButton(
                  label: apply
                      ? (changed ? 'Store & apply' : 'Apply')
                      : 'Store',
                  variant: apply ? ConsoleButtonVariant.destructive : ConsoleButtonVariant.primary,
                  onPressed: _busy || error != null || (!changed && !apply)
                      ? null
                      : () => _save(snapshot, review, apply),
                ),
          ],
        ),
      );
    },
  );

  Widget _active(StoredLan snapshot, ConsolePalette palette) {
    final peer = snapshot.endpoint;
    return Row(
      children: [
        Icon(Icons.lan_outlined, size: AppDesign.iconSize, color: palette.accent),
        const SizedBox(width: AppDesign.spaceSm),
        Expanded(
          child: Text(
            ['Active', snapshot.activeInterface, ?peer].join(' · '),
            style: AppDesign.type(AppDesign.controlLabel, color: palette.textSecondary),
          ),
        ),
      ],
    );
  }

  List<Widget> _editor(StoredLan snapshot) {
    return [
      Row(
        children: [
          const Expanded(child: Text('Stored mode')),
          ConsoleSelect<LanMode>(
            label: 'Stored mode',
            maxWidth: 165,
            value: _mode!,
            options: [
              for (final mode in snapshot.editable ? snapshot.modes : [_mode!])
                (mode, mode.label),
            ],
            onChanged: snapshot.editable && snapshot.modes.length > 1
                ? (mode) => setState(() {
                    _mode = mode;
                    if (mode == LanMode.dhcp) {
                      _ip.text = snapshot.stored.address;
                      _mask.text = snapshot.stored.mask;
                      _gateway.text = snapshot.stored.gateway;
                    }
                  })
                : null,
          ),
        ],
      ),
      if (_mode != LanMode.dhcp)
        for (final (label, controller) in [
          ('Address', _ip),
          ('Subnet mask', _mask),
          ('Gateway', _gateway),
        ])
          TextField(
            controller: controller,
            enabled: snapshot.editable,
            autocorrect: false,
            enableSuggestions: false,
            enableIMEPersonalizedLearning: false,
            keyboardType: TextInputType.url,
            decoration: InputDecoration(isDense: true, labelText: label),
            onChanged: (_) => setState(() {}),
          ),
    ];
  }

  List<Widget> _confirmation(
    StoredLan snapshot,
    LanValues desired,
    ConsolePalette palette,
  ) {
    final old = snapshot.stored;
    return [
      for (final (label, before, after) in [
        ('Mode', old.mode.label, desired.mode.label),
        if (desired.mode != LanMode.dhcp) ...[
          ('Address', old.address, desired.address),
          ('Subnet mask', old.mask, desired.mask),
          ('Gateway', old.gateway, desired.gateway),
        ],
      ])
        Column(
          crossAxisAlignment: CrossAxisAlignment.start,
          children: [
            Text(
              label,
              style: AppDesign.type(AppDesign.smallLabel, color: palette.mutedText),
            ),
            Text(
              before == after ? after : '$before → $after',
              style: AppDesign.type(
                AppDesign.body,
                color: before == after ? palette.text : palette.accent,
              ),
            ),
          ],
        ),
      if (desired.mode == LanMode.server)
        const Text('Use an isolated network with no other DHCP server.'),
      if (snapshot.canApply) ...[
        Text(
          'Applying can disconnect control. Keep physical access to the mixer.',
          style: AppDesign.type(AppDesign.body, color: palette.amber),
        ),
        Text(_reconnect(desired)),
        Row(
          children: [
            const Expanded(child: Text('Apply now')),
            ConsoleToggle(
              label: 'Apply now',
              value: _apply,
              onChanged: (value) => setState(() => _apply = value),
            ),
          ],
        ),
      ] else
        const Text('Stores the settings. They are not applied from here.'),
    ];
  }
}

/// The settings in a place of a steady height, with the progress over them.
class _Held extends StatelessWidget {
  final bool busy;
  final List<Widget> children;
  const _Held({required this.busy, required this.children});

  // The line of the connection, the mode and three fields.
  static const _height = AppDesign.controlHeight * 5 + AppDesign.spaceMd * 4;

  @override
  Widget build(BuildContext context) => Column(
    mainAxisSize: MainAxisSize.min,
    crossAxisAlignment: CrossAxisAlignment.stretch,
    children: [
      ConsoleBusyBar(busy: busy),
      const SizedBox(height: AppDesign.spaceMd),
      ConstrainedBox(
        constraints: const BoxConstraints(minHeight: _height),
        child: ExcludeFocus(
          excluding: busy,
          child: IgnorePointer(
            ignoring: busy,
            child: Opacity(
              opacity: busy ? 0.5 : 1,
              child: Column(
                mainAxisSize: MainAxisSize.min,
                crossAxisAlignment: CrossAxisAlignment.stretch,
                spacing: AppDesign.spaceMd,
                children: children,
              ),
            ),
          ),
        ),
      ),
    ],
  );
}
