#import <CoreML/CoreML.h>

// The pinned model has a fixed 20 x 1 x 1 x 128 batch. Publish it through
// the Rust model guard, which also serializes release and prediction.
static MLModel *ranker;

// Called only under the same Rust lock as open and predict. ARC releases
// the strong reference on the blocking worker.
void worksha_bge_close(void) {
    @autoreleasepool {
        ranker = nil;
    }
}

bool worksha_bge_open(const char *path) {
    @autoreleasepool {
        @try {
            if (@available(macOS 15.0, *)) {
                NSURL *url = [NSURL fileURLWithFileSystemRepresentation:path
                    isDirectory:YES relativeToURL:nil];
                NSURL *compiled = [url.pathExtension isEqualToString:@"mlmodelc"]
                    ? url : [MLModel compileModelAtURL:url error:NULL];
                if (!compiled) return false;
                MLModelConfiguration *config = [MLModelConfiguration new];
                config.computeUnits = MLComputeUnitsCPUAndGPU;
                ranker = [MLModel modelWithContentsOfURL:compiled configuration:config error:NULL];
                return ranker != nil;
            }
        } @catch (NSException *exception) {
            return false;
        }
        return false;
    }
}

bool worksha_bge_rank(const int32_t ids[2560], const int32_t mask[2560], float out[20]) {
    @autoreleasepool {
        @try {
            if (!ranker) return false;
            NSArray *shape = @[@20, @1, @1, @128];
            MLMultiArray *tokens = [[MLMultiArray alloc] initWithShape:shape
                dataType:MLMultiArrayDataTypeInt32 error:NULL];
            MLMultiArray *attention = [[MLMultiArray alloc] initWithShape:shape
                dataType:MLMultiArrayDataTypeInt32 error:NULL];
            if (!tokens || !attention) return false;
            for (NSUInteger i = 0; i < 2560; i++) {
                tokens[i] = @(ids[i]);
                attention[i] = @(mask[i]);
            }
            MLDictionaryFeatureProvider *input = [[MLDictionaryFeatureProvider alloc]
                initWithDictionary:@{@"input_ids": tokens, @"attention_mask": attention} error:NULL];
            if (!input) return false;
            id<MLFeatureProvider> result = [ranker predictionFromFeatures:input error:NULL];
            MLMultiArray *scores = [result featureValueForName:@"logit"].multiArrayValue;
            if (scores.count != 20) return false;
            for (NSUInteger i = 0; i < 20; i++) out[i] = scores[i].floatValue;
            return true;
        } @catch (NSException *exception) {
            return false;
        }
    }
}
