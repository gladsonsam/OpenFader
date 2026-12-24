part of '../settings.dart';

/// How the mixer page of this device looks.
class _LayoutDetail extends StatelessWidget {
  final SettingsStore store;

  /// Null while no mixer is open.
  final VoidCallback? onEdit;
  final void Function(String) toast;
  const _LayoutDetail({
    required this.store,
    required this.onEdit,
    required this.toast,
  });

  @override
  Widget build(BuildContext context) {
    final layouts = store.layouts;
    final ready = layouts.unavailable == null;
    final backups = ready ? layouts.backups : const <LayoutBackup>[];
    return _Form([
      ConsoleFormRow('Mixer page', [
        _Key(
          'Edit mixer',
          label: 'Edit',
          trailing: Icons.chevron_right,
          unavailableReason: onEdit == null ? 'Open a mixer first' : null,
          onTap: (_) => onEdit?.call(),
        ),
      ]),
      if (ready) ...[
        ConsoleFormRow('Setups', [
          for (final setup in layouts.setups)
            _Key(
              'Setup ${setup.name}',
              label: setup.name,
              on: setup.id == layouts.setup,
              choice: true,
              onTap: (key) => _setup(context, key, setup),
            ),
          _Key(
            'New setup',
            label: 'New',
            trailing: Icons.add,
            onTap: (_) async {
              final name = await _name(context);
              if (name == null) return;
              await layouts.addSetup(name);
              toast('“$name” is in use');
            },
          ),
        ]),
        ConsoleFormRow('Starting layouts', [
          for (final start in StartLayout.values)
            _Key(
              'Starting layout ${start.label}',
              label: start.label,
              onTap: (_) => _startFrom(context, start),
            ),
        ]),
        ConsoleFormRow('Layout file', [
          _Key(
            'Save to a file',
            label: 'Save',
            onTap: (_) async {
              if (await layouts.save()) toast('Layout saved');
            },
          ),
          _Key(
            'Open a file',
            label: 'Open',
            onTap: (_) async {
              final picked = await layouts.pick();
              if (picked == null || !context.mounted) return;
              final open = await showConsoleConfirmation(
                context,
                title: 'Open this layout?',
                message:
                    '“${picked.name}” replaces the pages, strips, buttons and colors of this mixer. You can go back to the present layout.',
                confirmLabel: 'Open layout',
              );
              if (open == true) toast(await layouts.open(picked.file));
            },
          ),
          if (layouts.canShare)
            _Key(
              'Share',
              onTap: (_) async {
                if (await layouts.share()) toast('Layout shared');
              },
            ),
        ]),
      ],
      if (layouts.hasPrevious || backups.isNotEmpty)
        ConsoleFormRow('Go back to', [
          if (layouts.hasPrevious)
            _Key(
              'Go back to previous layout',
              label: 'Previous layout',
              onTap: (_) async {
                await layouts.goBack();
                toast('Previous layout is back');
              },
            ),
          if (backups.isNotEmpty)
            _Key(
              'Earlier layouts',
              trailing: Icons.arrow_drop_down,
              onTap: (key) => _earlier(context, key, backups),
            ),
        ]),
    ]);
  }

  Future<void> _startFrom(BuildContext context, StartLayout start) async {
    final open = await showConsoleConfirmation(
      context,
      title: 'Use this layout?',
      message:
          'The starting layout for ${start.label.toLowerCase()} replaces the present one. You can go back to the present layout.',
      confirmLabel: 'Use layout',
    );
    if (open != true) return;
    await store.layouts.startFrom(start);
    toast('${start.label} layout is on');
  }

  Future<void> _earlier(
    BuildContext context,
    BuildContext anchor,
    List<LayoutBackup> backups,
  ) async {
    String when(DateTime at) {
      final words = MaterialLocalizations.of(context);
      final time = words.formatTimeOfDay(
        TimeOfDay.fromDateTime(at),
        alwaysUse24HourFormat: MediaQuery.alwaysUse24HourFormatOf(context),
      );
      final today = DateUtils.isSameDay(at, DateTime.now());
      return '${today ? 'Today' : words.formatShortMonthDay(at)}, $time';
    }

    final chosen = await showAnchoredMenu<LayoutBackup>(anchor, [
      for (final backup in backups)
        PopupMenuItem(
          value: backup,
          child: Text(
            '${when(backup.at)} · ${backup.setup}',
            maxLines: 1,
            overflow: TextOverflow.ellipsis,
          ),
        ),
    ]);
    if (chosen == null || !context.mounted) return;
    final open = await showConsoleConfirmation(
      context,
      title: 'Open this layout?',
      message:
          'The layout from ${when(chosen.at)} replaces the present one. You can go back to the present layout.',
      confirmLabel: 'Open layout',
    );
    if (open == true) toast(await store.layouts.open(chosen.file));
  }

  Future<String?> _name(BuildContext context, [LayoutSetup? setup]) async {
    final name = await showConsoleTextInput(
      context,
      title: setup == null ? 'New setup' : 'Rename setup',
      fieldLabel: 'Setup name',
      hintText: 'Person or venue',
      initialValue: setup?.name ?? '',
      confirmLabel: setup == null ? 'Add' : 'Rename',
      maxLength: 36,
      validate: (value) {
        final name = value.trim().toLowerCase();
        if (name.isEmpty) return 'Enter a name.';
        return store.layouts.setups.any(
              (other) =>
                  other.id != setup?.id && other.name.toLowerCase() == name,
            )
            ? 'Choose a different name.'
            : null;
      },
    );
    return name?.trim();
  }

  Future<void> _setup(
    BuildContext context,
    BuildContext anchor,
    LayoutSetup setup,
  ) async {
    final layouts = store.layouts;
    final used = setup.id == layouts.setup;
    final action = await showAnchoredMenu<Future<void> Function()>(anchor, [
      if (!used)
        PopupMenuItem(
          value: () async {
            await layouts.useSetup(setup);
            toast('“${setup.name}” is in use');
          },
          child: const Text('Use'),
        ),
      PopupMenuItem(
        value: () async {
          final name = await _name(context, setup);
          if (name != null) await layouts.renameSetup(setup, name);
        },
        child: const Text('Rename'),
      ),
      if (!used)
        PopupMenuItem(
          value: () async {
            final delete = await showConsoleConfirmation(
              context,
              title: 'Delete “${setup.name}”?',
              message: store.prefs.autoBackup
                  ? 'Its layout stays in Earlier layouts for a while.'
                  : 'Its layout is deleted with it.',
              confirmLabel: 'Delete setup',
            );
            if (delete != true) return;
            await layouts.deleteSetup(setup);
            toast('“${setup.name}” deleted');
          },
          child: const Text('Delete'),
        ),
    ]);
    await action?.call();
  }
}
