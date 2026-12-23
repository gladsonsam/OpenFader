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
  });

  /// Rows of the panel around it, instead of a panel.
  final bool section;
  final RemoteAccessView view;
  final bool busy;
  final Future<void> Function(RemoteAccessEdit) onApply;
  final ValueChanged<String> onRevoke;

  /// Set where the channels are chosen on their strips.
  final ValueChanged<StripsAsked>? onAskStrips;

  Future<void> _default(BuildContext context, RemoteRole role) async {
    if (role == view.defaultRole) return;
    final full = role == RemoteRole.full;
    final confirmed = await showConsoleConfirmation(
      context,
      title: full
          ? 'Give new devices full access?'
          : 'Start new devices read only?',
      message: full
          ? 'Anyone signing in again can get full access. Current sessions keep their roles.'
          : 'Current sessions keep their roles. New sign-ins need your approval to edit.',
      confirmLabel: full ? 'Allow full access' : 'Set read only',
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
            ? 'This device can edit the full mixer, scenes and recorder.'
            : 'New sign-ins will start read only. Other joined devices keep their roles.',
        confirmLabel: full ? 'Grant full access' : 'Apply',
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
        message: 'It will disconnect and need to join again.',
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
    final rows = [
      ConsoleSelectRow<RemoteRole>(
        label: view.persistent ? 'New devices' : 'New this session',
        labelWidth: AppDesign.touchTarget * 3 + AppDesign.spaceSm,
        value: view.defaultRole,
        options: [
          for (final role in [RemoteRole.readOnly, RemoteRole.full])
            (role, role.label),
        ],
        onChanged: busy ? null : (role) => _default(context, role),
      ),
      if (view.clients.isEmpty) const ConsolePanelNote('No joined devices'),
      for (final client in view.clients)
        ConsoleSectionRow(
          height: _rowHeight,
          children: [
            Expanded(
              child: InkWell(
                onTap: busy ? null : () => _client(context, client),
                child: Padding(
                  padding: const EdgeInsets.symmetric(
                    horizontal: AppDesign.spaceMd,
                  ),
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
                              client.hold != null
                                  ? 'Read only · ${client.hold!.label}'
                                  : [
                                      client.role.label,
                                      if (client.connections == 0) 'Offline',
                                      if (client.connections > 1)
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
        ),
    ];
    return section
        ? ConsoleSectionColumn(children: rows)
        : ConsoleSections(children: rows);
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
        client.hold != null ||
        musician &&
            (mainFaders != client.mainFaders ||
                selected.length != client.stripKeys.length ||
                !selected.containsAll(client.stripKeys));
    final valid =
        !musician ||
        view.targets.any((t) => t.source && selected.contains(t.key));
    return ConsoleDialog(
      title: client.device ?? 'Device ${client.name}',
      content: SizedBox(
        width: AppDesign.dialogMaxWidth,
        child: Column(
          crossAxisAlignment: CrossAxisAlignment.stretch,
          children: [
            ConsoleSections(
              children: [
                ConsoleChoiceGrid<RemoteRole>(
                  options: [
                    for (final choice in RemoteRole.values)
                      (choice, choice.label),
                  ],
                  isOn: (choice) => choice == role,
                  onTap: (choice) => setState(() => role = choice),
                ),
              ],
            ),
            // Stays in place for the other roles, so nothing moves.
            Visibility.maintain(
              visible: musician,
              child: Column(
                crossAxisAlignment: CrossAxisAlignment.stretch,
                children: [
                  Padding(
                    padding: AppDesign.fieldPadding,
                    child: Text(
                      view.targets.any((t) => t.source)
                          ? view.targets.any(
                                  (t) => t.mix && selected.contains(t.key),
                                )
                                ? 'Controls its own mix. Channel settings stay locked.'
                                : 'Allows mutes, processing and selected sends. The main mix stays locked.'
                          : 'No inputs available for this mixer.',
                      style: TextStyle(color: p.mutedText),
                    ),
                  ),
                  ConsoleSections(
                    children: [
                      ConsolePreferenceRow(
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
                    if (view.targets.any((t) => t.source == source)) ...[
                      ConsoleSectionTitle(
                        source ? 'Inputs & returns' : 'Sends',
                      ),
                      ConsoleSections(
                        children: [
                          if (source && widget.onStrips)
                            ConsoleKey(
                              section: true,
                              width: double.infinity,
                              label:
                                  '${view.targets.where((t) => t.source && selected.contains(t.key)).length}',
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
