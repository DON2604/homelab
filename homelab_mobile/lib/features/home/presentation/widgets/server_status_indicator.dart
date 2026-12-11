import 'package:flutter/material.dart';
import 'package:flutter_riverpod/flutter_riverpod.dart';
import 'package:homelab_mobile/core/theme/app_theme.dart';
import 'package:homelab_mobile/core/widgets/server_settings_dialog.dart';
import 'package:homelab_mobile/features/faces/presentation/providers/faces_provider.dart';
import 'package:homelab_mobile/features/gallery/presentation/providers/media_provider.dart';

/// Opens the server address dialog and reloads everything if it changed.
Future<void> changeServer(BuildContext context, WidgetRef ref) async {
  if (await showServerSettingsDialog(context)) {
    ref.invalidate(mediaNotifierProvider);
    ref.invalidate(serverStatusProvider);
    ref.invalidate(folderCountProvider);
    ref.invalidate(personsProvider);
  }
}

/// Online/Offline dot; tap to change the server address.
class ServerStatusIndicator extends ConsumerWidget {
  const ServerStatusIndicator({super.key});

  @override
  Widget build(BuildContext context, WidgetRef ref) {
    final theme = Theme.of(context);
    final status = ref.watch(serverStatusProvider);
    final muted = AppTheme.onSurface.withAlpha(128);

    final Widget label = status.when(
      data: (isOnline) => _dot(
        theme,
        isOnline ? 'Online' : 'Offline',
        isOnline ? Colors.green : Colors.red,
      ),
      loading: () => Text(
        'Checking...',
        style: theme.textTheme.labelSmall?.copyWith(color: muted),
      ),
      error: (_, _) => _dot(theme, 'Offline', Colors.red),
    );

    return GestureDetector(
      behavior: HitTestBehavior.opaque,
      onTap: () => changeServer(context, ref),
      child: Row(
        mainAxisSize: MainAxisSize.min,
        children: [
          label,
          const SizedBox(width: 4),
          Icon(Icons.edit_outlined, size: 12, color: muted),
        ],
      ),
    );
  }

  Widget _dot(ThemeData theme, String text, Color color) {
    return Row(
      mainAxisSize: MainAxisSize.min,
      children: [
        Container(
          width: 8,
          height: 8,
          decoration: BoxDecoration(color: color, shape: BoxShape.circle),
        ),
        const SizedBox(width: 4),
        Text(
          text,
          style: theme.textTheme.labelSmall?.copyWith(
            color: color,
            fontWeight: FontWeight.bold,
          ),
        ),
      ],
    );
  }
}
