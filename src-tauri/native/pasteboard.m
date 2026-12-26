#import <AppKit/AppKit.h>

/* The clipboard, for its history: what the text API can't say. */

/* How often the clipboard has changed. `secret` is set for what a password
 * manager copied, or something meant to be gone in a moment: apps mark those
 * so that histories leave them alone (nspasteboard.org). */
long samlu_clipboard_look(bool *secret) {
    @autoreleasepool {
        NSPasteboard *board = NSPasteboard.generalPasteboard;
        NSArray<NSPasteboardType> *types = board.types;
        *secret = [types containsObject:@"org.nspasteboard.ConcealedType"] ||
                  [types containsObject:@"org.nspasteboard.TransientType"] ||
                  [types containsObject:@"com.agilebits.onepassword"];
        return board.changeCount;
    }
}

/* The files on the clipboard: their paths, each ended by a zero, in a buffer
 * the caller frees with free(). NULL when there are none. */
char *samlu_clipboard_files(size_t *length) {
    @autoreleasepool {
        *length = 0;
        NSArray<NSURL *> *urls =
            [NSPasteboard.generalPasteboard readObjectsForClasses:@[ NSURL.class ]
                                                          options:@{NSPasteboardURLReadingFileURLsOnlyKey : @YES}];
        NSMutableData *joined = [NSMutableData data];
        for (NSURL *url in urls) {
            const char *path = url.filePathURL.fileSystemRepresentation;
            if (path != NULL) [joined appendBytes:path length:strlen(path) + 1];
        }
        if (joined.length == 0) return NULL;
        char *copy = malloc(joined.length);
        if (copy == NULL) return NULL;
        memcpy(copy, joined.bytes, joined.length);
        *length = joined.length;
        return copy;
    }
}

/* Puts files on the clipboard, as copying them in Finder does. */
bool samlu_clipboard_write_files(const char *const *paths, size_t count) {
    @autoreleasepool {
        NSMutableArray<NSURL *> *urls = [NSMutableArray array];
        for (size_t index = 0; index < count; index++) {
            NSURL *url = [NSURL fileURLWithFileSystemRepresentation:paths[index] isDirectory:NO relativeToURL:nil];
            if (url != nil) [urls addObject:url];
        }
        if (urls.count == 0) return false;
        NSPasteboard *board = NSPasteboard.generalPasteboard;
        [board clearContents];
        return [board writeObjects:urls];
    }
}
