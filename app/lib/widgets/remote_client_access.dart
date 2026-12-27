import 'package:material_ui/material_ui.dart';

import '../core/join_host.dart' show StripsAsked;
import '../core/remote_access.dart';
import '../ui/console.dart';

/// Desktop owner controls. The editor returns a review; the host adapter
/// checks it against current session metadata and confirms the readback.
class RemoteClientAccess extends StatelessWidget {
  const RemoteClientAccess({
    super.key,
    required this.view,
    required this.busy,
    required this.onApply,
    required this.onRevoke,
    this.onAskStrips,
    this.section = false,
    this.newDevices = true,
  });

  /// Whether [section] rows start with what new devices get.
  final bool newDevices;

  /// Rows of the panel around it, instead of a panel.
  final bool section;
  final RemoteAccessView view;
  final bool busy;
  final Future<void> Function(RemoteAccessEdit) onApply;
  final ValueChanged<String> onRevoke;

  /// Set where the channels are chosen on their strips.
  final ValueChanged<StripsAsked>? onAskStrips;

  /// What view only means for new devices, wherever it is set.
  static const _newLook =
      'New devices can only look until you give them access. Known devices keep theirs.';

  /// Sets what devices get that join for the first time.
  static Future<void> chooseDefault(
    BuildContext context,
    RemoteAccessView view,
    RemoteRole role,
    Future<void> Function(RemoteAccessEdit) onApply,
  ) async {
    if (role == view.defaultRole) return;
    final full = role == RemoteRole.full;
    final confirmed = await showConsoleConfirmation(
      context,
      title: full
          ? 'Give new devices full access?'
          : 'Start new devices view only?',
      message: full
          ? 'Any device that connects can then change the mixer. Known devices keep their access.'
          : _newLook,
      confirmLabel: full ? 'Allow full access' : 'Set view only',
      danger: full,
    );
    if (!confirmed || !context.mounted) return;
    await onApply(RemoteAccessEdit(view, role));
  }

  Future<void> _client(BuildContext context, RemoteClientGrant client) =>
      edit(context, view, client, onApply: onApply, onAskStrips: onAskStrips);

  /// Opens the role of one client. [draft] is what was chosen for it before.
  static Future<void> edit(
    BuildContext context,
    RemoteAccessView view,
    RemoteClientGrant client, {
    required Future<void> Function(RemoteAccessEdit) onApply,
    ValueChanged<StripsAsked>? onAskStrips,
    RemoteAccessDraft? draft,
  }) async {
    final answer = await showConsoleDialog<Object>(
      context,
      builder: (context) => _RoleEditor(
        view: view,
        client: client,
        draft: draft,
        onStrips: onAskStrips != null,
      ),
    );
    if (!context.mounted) return;
    if (answer is StripsAsked) return onAskStrips?.call(answer);
    if (answer is! RemoteAccessEdit) return;
    final reviewed = answer;
    if (reviewed.protectNew || reviewed.role == RemoteRole.full) {
      final full = reviewed.role == RemoteRole.full;
      final confirmed = await showConsoleConfirmation(
        context,
        title: full
            ? 'Give ${client.name} full access?'
            : 'Restrict this device?',
        message: full
            ? 'It can then change the whole mixer, scenes and recordings.'
            : client.unkept
            ? 'Its app is older and can come back as a new device. Update OpenFader on it.\n\n$_newLook'
            : _newLook,
        confirmLabel: full ? 'Allow full access' : 'Apply',
        danger: full,
      );
      if (!confirmed || !context.mounted) return;
    }
    await onApply(reviewed);
  }

  Future<void> _remove(BuildContext context, RemoteClientGrant client) async {
    if (client.device != null) {
      final confirmed = await showConsoleConfirmation(
        context,
        title: 'Remove ${client.name}?',
        message:
            'It disconnects now and loses this access. It can sign in again and wait for a new decision.',
        confirmLabel: 'Remove',
        danger: true,
      );
      if (!confirmed || !context.mounted) return;
    }
    onRevoke(client.id);
  }

  @override
  Widget build(BuildContext context) {
    final p = ConsolePalette.of(context);
    final fresh = view.persistent ? 'New devices' : 'New until next start';
    final clients = [
      if (view.clients.isEmpty) const ConsolePanelNote('No joined devices'),
      for (final client in view.clients) _row(context, client, p),
    ];
    const starting = [RemoteRole.readOnly, RemoteRole.full];
    if (!section) {
      return ConsoleGroupColumns(
        most: 2,
        children: [
          ConsoleGroup(
            title: fresh,
            children: [
              ConsoleKeys(
                columns: starting.length,
                children: [
                  for (final role in starting)
                    ConsoleKey(
                      expand: true,
                      label: role.label,
                      semanticLabel: '$fresh, ${role.label}',
                      toggle: true,
                      on: role == view.defaultRole,
                      outlined: true,
                      onPressed: busy
                          ? null
                          : () => chooseDefault(context, view, role, onApply),
                    ),
                ],
              ),
            ],
          ),
          ConsoleSections(
            children: [
              const Padding(
                padding: AppDesign.panelPadding,
                child: ConsoleGroupTitle('Joined devices'),
              ),
              ...clients,
            ],
          ),
        ],
      );
    }
    return ConsoleSectionColumn(
      children: [
        if (newDevices)
          ConsoleSelectRow<RemoteRole>(
            label: fresh,
            labelWidth: AppDesign.touchTarget * 3 + AppDesign.spaceSm,
            value: view.defaultRole,
            options: [for (final role in starting) (role, role.label)],
            onChanged: busy
                ? null
                : (role) => chooseDefault(context, view, role, onApply),
          ),
        ...clients,
      ],
    );
  }

  /// One joined device.
  Widget _row(
    BuildContext context,
    RemoteClientGrant client,
    ConsolePalette p,
  ) => ConsoleSectionRow(
    height: _rowHeight,
    children: [
      Expanded(
        child: InkWell(
          onTap: busy ? null : () => _client(context, client),
          child: Padding(
            padding: const EdgeInsets.symmetric(horizontal: AppDesign.spaceMd),
            child: Row(
              spacing: AppDesign.spaceMd,
              children: [
                Icon(
                  client.device == null
                      ? Icons.person_outline
                      : Icons.phonelink,
                  size: AppDesign.iconSize,
                  color: p.mutedText,
                ),
                Expanded(
                  child: Column(
                    mainAxisAlignment: MainAxisAlignment.center,
                    crossAxisAlignment: CrossAxisAlignment.start,
                    children: [
                      ConsoleText(
                        client.name,
                        role: ConsoleTextRole.controlLabel,
                        weight: FontWeight.w600,
                        maxLines: 1,
                        overflow: TextOverflow.ellipsis,
                      ),
                      ConsoleText(
                        [
                          if (client.hold case final hold?) ...[
                            'View only',
                            hold.label,
                          ] else if (client.waiting) ...[
                            'View only',
                            'waiting for access',
                          ] else
                            client.role.label,
                          if (client.connections == 0)
                            _lastHere(context, client.seen)
                          else if (client.connections == 1)
                            'Connected'
                          else
                            '${client.connections} connections',
                        ].join(' · '),
                        role: ConsoleTextRole.caption,
                        tone: ConsoleTextTone.muted,
                        maxLines: 1,
                        overflow: TextOverflow.ellipsis,
                      ),
                    ],
                  ),
                ),
                ConsoleEndIcon(Icons.chevron_right, color: p.mutedText),
              ],
            ),
          ),
        ),
      ),
      ConsoleIconKey(
        label: 'Remove ${client.name}',
        icon: Icons.delete_outline,
        height: _rowHeight,
        onPressed: busy ? null : () => _remove(context, client),
      ),
    ],
  );

  static String _lastHere(BuildContext context, DateTime? at) {
    if (at == null) return 'Offline';
    final words = MaterialLocalizations.of(context);
    final now = DateTime.now();
    return 'Last here ${DateUtils.isSameDay(at, now)
        ? words.formatTimeOfDay(TimeOfDay.fromDateTime(at), alwaysUse24HourFormat: MediaQuery.alwaysUse24HourFormatOf(context))
        : at.year == now.year
        ? words.formatShortMonthDay(at)
        : words.formatShortDate(at)}';
  }

  static const _rowHeight = AppDesign.touchTarget + AppDesign.spaceMd;
}

class _RoleEditor extends StatefulWidget {
  const _RoleEditor({
    required this.view,
    required this.client,
    required this.draft,
    required this.onStrips,
  });
  final RemoteAccessView view;
  final RemoteClientGrant client;
  final RemoteAccessDraft? draft;

  /// The channels are chosen on the mixer and not here.
  final bool onStrips;

  @override
  State<_RoleEditor> createState() => _RoleEditorState();
}

class _RoleEditorState extends State<_RoleEditor> {
  late RemoteRole role = widget.draft == null
      ? widget.client.role
      : RemoteRole.musician;
  late final selected = {...widget.draft?.strips ?? widget.client.stripKeys};
  late bool mainFaders =
      widget.draft?.mainFaders ??
      (widget.client.role == RemoteRole.musician && widget.client.mainFaders);

  void _askStrips() {
    final from = {
      for (final target in widget.view.targets)
        if (target.source) target.key,
    };
    Navigator.pop(
      context,
      StripsAsked(
        from,
        selected.intersection(from),
        device: RemoteAccessDraft(
          widget.client.id,
          Set.unmodifiable(selected),
          mainFaders,
        ),
      ),
    );
  }

  @override
  Widget build(BuildContext context) {
    final p = ConsolePalette.of(context);
    final view = widget.view;
    final client = widget.client;
    final musician = role == RemoteRole.musician;
    final changed =
        role != client.role ||
        client.waiting ||
        client.hold != null ||
        musician &&
            (mainFaders != client.mainFaders ||
                selected.length != client.stripKeys.length ||
                !selected.containsAll(client.stripKeys));
    final mixes = view.targets.any((t) => t.mix);
    final hasMix = view.targets.any((t) => t.mix && selected.contains(t.key));
    final valid =
        !musician ||
        view.targets.any((t) => t.source && selected.contains(t.key)) &&
            (hasMix || !mixes);
    return ConsoleDialog(
      title: (client.device ?? client.label) == null
          ? 'Device ${client.name}'
          : client.name,
      content: SizedBox(
        width: AppDesign.dialogMaxWidth,
        child: Column(
          crossAxisAlignment: CrossAxisAlignment.stretch,
          children: [
            ConsoleGroup(
              title: 'Access',
              children: [
                ConsoleChoiceGrid<RemoteRole>(
                  inset: 0,
                  options: [
                    for (final choice in RemoteRole.values)
                      (choice, choice.label),
                  ],
                  isOn: (choice) => choice == role,
                  onTap: (choice) => setState(() {
                    role = choice;
                    // Only the mix is left to choose, as for a new device.
                    if (choice == RemoteRole.musician && selected.isEmpty) {
                      selected.addAll([
                        for (final t in view.targets)
                          if (t.source) t.key,
                      ]);
                    }
                  }),
                ),
              ],
            ),
            const SizedBox(height: AppDesign.spaceMd),
            // Stays in place for the other roles, so nothing moves.
            Visibility(
              visible: musician,
              maintainState: true,
              maintainAnimation: true,
              maintainSize: true,
              child: Column(
                crossAxisAlignment: CrossAxisAlignment.stretch,
                spacing: AppDesign.spaceMd,
                children: [
                  ConsoleGroup(
                    title: 'Main mix',
                    note: view.targets.any((t) => t.source)
                        ? hasMix
                              ? 'Controls its own mix. Channel settings stay locked.'
                              : mixes
                              ? 'Choose a mix under Sends.'
                              : 'Allows mutes, gain, processing and selected sends. The main mix stays locked.'
                        : 'No inputs available for this mixer.',
                    children: [
                      ConsolePreferenceRow(
                        inset: 0,
                        label: 'Move main-mix faders',
                        description: 'Selected inputs, up to -10 dB',
                        trailing: ConsoleSwitch(
                          label: 'Move main-mix faders',
                          value: mainFaders,
                          onChanged: (value) =>
                              setState(() => mainFaders = value),
                        ),
                      ),
                    ],
                  ),
                  for (final source in [true, false])
                    if (view.targets.any((t) => t.source == source))
                      ConsoleGroup(
                        title: source ? 'Channels' : 'Sends',
                        children: [
                          if (source && widget.onStrips)
                            ConsoleKey(
                              width: double.infinity,
                              label: switch (view.targets
                                  .where(
                                    (t) => t.source && selected.contains(t.key),
                                  )
                                  .length) {
                                1 => '1 channel',
                                final count => '$count channels',
                              },
                              semanticLabel: 'Choose channels on the mixer',
                              icon: Icons.mic_none,
                              trailing: ConsoleEndIcon(
                                Icons.chevron_right,
                                color: p.mutedText,
                              ),
                              onPressed: _askStrips,
                            )
                          else
                            ConsoleChoiceGrid<String>(
                              inset: 0,
                              options: [
                                for (final target in view.targets)
                                  if (target.source == source)
                                    (target.key, target.label),
                              ],
                              isOn: selected.contains,
                              onTap: (key) => setState(() {
                                if (!selected.remove(key)) selected.add(key);
                              }),
                            ),
                        ],
                      ),
                ],
              ),
            ),
          ],
        ),
      ),
      actions: consoleDialogActions(
        context,
        confirmLabel: 'Apply',
        onConfirm: !valid || !changed
            ? null
            : () => Navigator.pop(
                context,
                RemoteAccessEdit(
                  view,
                  role,
                  client: client,
                  strips: musician ? Set.unmodifiable(selected) : const {},
                  mainFaders: musician && mainFaders,
                ),
              ),
      ),
    );
  }
}
