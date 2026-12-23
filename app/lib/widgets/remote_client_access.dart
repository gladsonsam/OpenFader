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
  });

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
          ? 'Give new clients full access?'
          : 'Start new clients read-only?',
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
            : 'Restrict this client?',
        message: full
            ? 'This client can edit the full mixer, scenes and recorder.'
            : 'New sign-ins will start read-only. Other signed-in clients keep their roles.',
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
    final note = TextStyle(color: p.mutedText);
    // Every row has a picture of the same size, so all names start in line.
    Widget picture(IconData icon) =>
        Icon(icon, size: AppDesign.iconSize, color: p.mutedText);
    return Column(
      crossAxisAlignment: CrossAxisAlignment.stretch,
      children: [
        Row(
          spacing: AppDesign.spaceMd,
          children: [
            picture(Icons.person_add_alt),
            Expanded(
              child: Text(
                view.persistent ? 'New clients' : 'New clients · this session',
                maxLines: 1,
                overflow: TextOverflow.ellipsis,
                style: note,
              ),
            ),
            ConsoleSelect<RemoteRole>(
              label: 'New client access',
              value: view.defaultRole,
              options: [
                for (final role in [RemoteRole.readOnly, RemoteRole.full])
                  (role, role.label),
              ],
              onChanged: busy ? null : (role) => _default(context, role),
            ),
          ],
        ),
        if (view.clients.isEmpty) Text('No authorized clients', style: note),
        for (final client in view.clients)
          ListTile(
            contentPadding: EdgeInsets.zero,
            horizontalTitleGap: AppDesign.spaceMd,
            minLeadingWidth: AppDesign.iconSize,
            enabled: !busy,
            leading: picture(
              client.device == null ? Icons.person_outline : Icons.phonelink,
            ),
            title: Text(
              client.name,
              maxLines: 1,
              overflow: TextOverflow.ellipsis,
            ),
            subtitle: Text(
              client.hold != null
                  ? 'Read only · ${client.hold!.label}'
                  : [
                      client.role.label,
                      if (client.connections == 0) 'Offline',
                      if (client.connections > 1)
                        '${client.connections} connections',
                    ].join(' · '),
              maxLines: 1,
              overflow: TextOverflow.ellipsis,
            ),
            onTap: busy ? null : () => _client(context, client),
            trailing: Row(
              mainAxisSize: MainAxisSize.min,
              children: [
                ConsoleButton(
                  label: client.device == null ? 'Revoke' : 'Remove',
                  variant: ConsoleButtonVariant.quiet,
                  onPressed: busy ? null : () => _remove(context, client),
                ),
                Icon(Icons.chevron_right, color: p.mutedText),
              ],
            ),
          ),
      ],
    );
  }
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
      title: client.device ?? 'Client ${client.name}',
      content: SizedBox(
        width: AppDesign.dialogMaxWidth,
        child: Column(
          crossAxisAlignment: CrossAxisAlignment.start,
          children: [
            Wrap(
              spacing: AppDesign.spaceSm,
              runSpacing: AppDesign.spaceSm,
              children: [
                for (final choice in RemoteRole.values)
                  ConsoleButton(
                    label: choice.label,
                    selected: choice == role,
                    onPressed: () => setState(() => role = choice),
                  ),
              ],
            ),
            // Stays in place for the other roles, so nothing moves.
            Visibility.maintain(
              visible: musician,
              child: Column(
                crossAxisAlignment: CrossAxisAlignment.start,
                children: [
                  const SizedBox(height: AppDesign.spaceMd),
                  Text(
                    view.targets.any((t) => t.source)
                        ? 'Allows mutes, processing and selected sends. The main mix stays locked.'
                        : 'No inputs available for this mixer.',
                    style: TextStyle(color: p.mutedText),
                  ),
                  const SizedBox(height: AppDesign.spaceSm),
                  Row(
                    spacing: AppDesign.spaceMd,
                    children: [
                      Expanded(
                        child: Column(
                          crossAxisAlignment: CrossAxisAlignment.start,
                          children: [
                            Text(
                              'Move main-mix faders',
                              style: TextStyle(color: p.text),
                            ),
                            Text(
                              'Selected inputs, up to -10 dB',
                              style: TextStyle(color: p.mutedText),
                            ),
                          ],
                        ),
                      ),
                      ConsoleSwitch(
                        label: 'Move main-mix faders',
                        value: mainFaders,
                        onChanged: (value) =>
                            setState(() => mainFaders = value),
                      ),
                    ],
                  ),
                  for (final source in [true, false])
                    if (view.targets.any((t) => t.source == source)) ...[
                      const SizedBox(height: AppDesign.spaceMd),
                      Text(
                        source ? 'Inputs & returns' : 'Sends',
                        style: TextStyle(color: p.text),
                      ),
                      const SizedBox(height: AppDesign.spaceSm),
                      if (source && widget.onStrips)
                        ConsoleKey(
                          label:
                              '${view.targets.where((t) => t.source && selected.contains(t.key)).length}',
                          semanticLabel: 'Choose channels on the mixer',
                          icon: Icons.mic_none,
                          trailing: const Icon(Icons.chevron_right),
                          onPressed: _askStrips,
                        )
                      else
                        Wrap(
                          spacing: AppDesign.spaceSm,
                          runSpacing: AppDesign.spaceSm,
                          children: [
                            for (final target in view.targets.where(
                              (t) => t.source == source,
                            ))
                              ConsoleButton(
                                label: target.label,
                                selected: selected.contains(target.key),
                                onPressed: () => setState(() {
                                  if (!selected.remove(target.key)) {
                                    selected.add(target.key);
                                  }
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
      actions: [
        ConsoleButton(label: 'Cancel', onPressed: () => Navigator.pop(context)),
        ConsoleButton(
          label: 'Apply',
          variant: ConsoleButtonVariant.primary,
          onPressed: !valid || !changed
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
      ],
    );
  }
}
