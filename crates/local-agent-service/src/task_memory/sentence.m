#import <NaturalLanguage/NaturalLanguage.h>

// This bridge only reads the sentence models already available on the Mac.
// Return zero on unsupported systems, missing assets, or rejected inputs.
size_t worksha_sentence_vector(bool chinese, const unsigned char *utf8, size_t size,
                               float *out, size_t capacity) {
    @autoreleasepool {
        if (@available(macOS 11.0, *)) {
            @try {
                static NLEmbedding *models[2];
                static dispatch_once_t once[2];
                dispatch_once(&once[chinese], ^{
                    models[chinese] = [NLEmbedding sentenceEmbeddingForLanguage:
                        chinese ? NLLanguageSimplifiedChinese : NLLanguageEnglish];
                });
                NLEmbedding *model = models[chinese];
                NSUInteger dimension = model.dimension;
                if (dimension == 0 || dimension > capacity) return 0;
                NSString *text = [[NSString alloc] initWithBytes:utf8 length:size
                                                         encoding:NSUTF8StringEncoding];
                if (text && [model getVector:out forString:text]) return dimension;
            } @catch (NSException *exception) {
                return 0;
            }
        }
        return 0;
    }
}
